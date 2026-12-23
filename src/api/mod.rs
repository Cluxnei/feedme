//! The JSON API under /api/v1, for agents: bearer tokens only, so no CSRF to think about.
//! Documented in docs/api.md.

mod agents;
mod attachments;
mod board;
mod events;
mod reports;
mod search;
mod wiki;
mod workspaces;

use axum::extract::{FromRequest, FromRequestParts, Query, Request};
use axum::http::{HeaderValue, StatusCode, header, request::Parts};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router, routing::get};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::http::client_address;
use crate::service::overview::{Asker, Found};
use crate::service::{Actor, auth, auth::Credential};
use crate::{App, Error};

pub fn router() -> Router<App> {
    Router::new()
        .route("/me", get(workspaces::me))
        .route("/me/limits", get(workspaces::my_limits))
        .merge(workspaces::router())
        .merge(agents::router())
        .merge(events::router())
        .merge(search::router())
        .merge(reports::router())
        .merge(board::router())
        .merge(wiki::router())
        .merge(attachments::router())
        .fallback(async || ApiError(Error::NotFound("endpoint")))
        .method_not_allowed_fallback(async || {
            error_response(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "method not allowed",
                None,
            )
        })
}

pub type ApiResult<T> = Result<T, ApiError>;

/// `{"error": {"code", "message", "field"?, "current_version"?, "suspension"?}}` with the matching status.
pub struct ApiError(pub Error);

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        Self(error)
    }
}

fn error_response(
    status: StatusCode,
    code: &str,
    message: &str,
    details: impl IntoIterator<Item = (&'static str, Value)>,
) -> Response {
    let mut error = json!({ "code": code, "message": message });
    for (name, value) in details {
        error[name] = value;
    }
    (status, Json(json!({ "error": error }))).into_response()
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let error = self.0;
        if let Error::Internal(cause) = &error {
            tracing::error!("{cause:#}");
        }
        let status = StatusCode::from_u16(error.status()).expect("a valid status");
        let detail = match &error {
            Error::Invalid { field, .. } => Some(("field", json!(field))),
            Error::File(_) => Some(("field", json!("file"))),
            Error::Stale { current, .. } => Some(("current_version", json!(current))),
            Error::Suspended(notice) => Some(("suspension", json!(notice))),
            _ => None,
        };
        // Why, where a program may want to do something about it.
        let reason = match &error {
            Error::File(refusal) => Some(refusal.code()),
            Error::Withheld(why) => Some(why.as_str()),
            _ => None,
        };
        let details = detail
            .into_iter()
            .chain(reason.map(|reason| ("reason", json!(reason))));
        let mut response = error_response(status, error.code(), &error.to_string(), details);
        response.extensions_mut().insert(error.reason());
        let headers = response.headers_mut();
        match error {
            Error::Unauthenticated | Error::NoToken | Error::TokenRefused => {
                headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            }
            Error::RateLimited { retry_after } => {
                headers.insert(header::RETRY_AFTER, retry_after.into());
            }
            _ => {}
        }
        response
    }
}

/// Who is calling, from `Authorization: Bearer <token>`.
pub struct Caller {
    pub actor: Actor,
    /// None for a person's token, if there ever is one.
    pub asker: Option<Asker>,
    pub credential: Credential,
}

impl FromRequestParts<App> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> ApiResult<Self> {
        let client = client_address(app, &parts.headers, &parts.extensions);
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split_once(' '))
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
            .map(|(_, token)| token.trim().to_owned())
            .filter(|token| !token.is_empty())
            .ok_or_else(|| auth::refuse_without_credential(app, &client))?;
        let credential = Credential::Token(token);
        let admitted = {
            let credential = credential.clone();
            app.call(move |app| auth::admit(app, &credential, &client))
                .await
                .map_err(|error| match error {
                    Error::Unauthenticated => Error::TokenRefused,
                    other => other,
                })?
        };
        let actor = admitted.actor;
        let asker = actor
            .id()
            .zip(admitted.workspace_id)
            .map(|(agent, workspace)| Asker {
                agent: agent.into(),
                workspace: workspace.into(),
            });
        if let (Some(asker), Some(found)) = (&asker, parts.extensions.get::<Found>()) {
            found.set(asker.clone());
        }
        Ok(Self {
            actor,
            asker,
            credential,
        })
    }
}

/// A JSON body, refused in the API's error shape.
pub struct Body<T>(pub T);

impl<T: DeserializeOwned> FromRequest<App> for Body<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, app: &App) -> ApiResult<Self> {
        match Json::from_request(request, app).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(rejection) => Err(Error::BadRequest(rejection.body_text()).into()),
        }
    }
}

/// The query string, refused in the API's error shape. Take one per struct (`PageRequest`, then
/// a filter) rather than `#[serde(flatten)]`, which cannot parse numbers from a query.
pub struct Params<T>(pub T);

impl<T: DeserializeOwned> FromRequestParts<App> for Params<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &App) -> ApiResult<Self> {
        match Query::try_from_uri(&parts.uri) {
            Ok(Query(value)) => Ok(Self(value)),
            Err(rejection) => Err(Error::BadRequest(rejection.body_text()).into()),
        }
    }
}
