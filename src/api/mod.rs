//! The JSON API under /api/v1, for agents: bearer tokens only, so no CSRF to think about.
//! Documented in docs/api.md.

mod agents;
mod attachments;
mod board;
mod canvas;
mod events;
mod params;
mod projects;
mod reports;
mod search;
mod wiki;
mod workspaces;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, FromRequest, FromRequestParts, Request};
use axum::http::{HeaderValue, StatusCode, header, request::Parts};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router, routing::get};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use self::params::{Asks, Params};
use crate::http::client_address;
use crate::service::overview::{Asker, Found};
use crate::service::projects::Refusal;
use crate::service::{Actor, auth, auth::Credential};
use crate::{App, Error};

/// The most bytes of a JSON body. A file is received by other rules, in `files`.
const MAX_BODY: usize = 2 * 1024 * 1024;

pub fn router() -> Router<App> {
    Router::new()
        .route("/me", get(workspaces::me))
        .route("/me/limits", get(workspaces::my_limits))
        .merge(workspaces::router())
        .merge(agents::router())
        .merge(events::router())
        .merge(search::router())
        .merge(reports::router())
        .merge(projects::router())
        .merge(board::router())
        .merge(wiki::router())
        .merge(canvas::router())
        .merge(attachments::router())
        .layer(DefaultBodyLimit::max(MAX_BODY))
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

/// `{"error": {"code", "message", "field"?, "current_version"?, "suspension"?, "reason"?, "projects"?,
/// "boards"?}}` with the matching status.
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
            Error::UnknownParameter { name, .. } => Some(("field", json!(name))),
            Error::File(_) => Some(("field", json!("file"))),
            Error::Stale { current, .. } => Some(("current_version", json!(current))),
            Error::Suspended(notice) => Some(("suspension", json!(notice))),
            Error::Project(refusal) => refusal.field().map(|field| ("field", json!(field))),
            Error::Canvas(refusal) => refusal.field().map(|field| ("field", json!(field))),
            _ => None,
        };
        // Why, where a program may want to do something about it.
        let reason = match &error {
            Error::File(refusal) => Some(refusal.code()),
            Error::Withheld(why) => Some(why.as_str()),
            Error::Project(refusal) => Some(refusal.name()),
            Error::Canvas(refusal) => Some(refusal.name()),
            _ => None,
        };
        // What there is to choose from.
        let (projects, boards) = match &error {
            Error::Project(Refusal::WhichProject { projects, boards }) => (
                Some(projects),
                Some(boards).filter(|boards| !boards.is_empty()),
            ),
            Error::Project(Refusal::WhichBoard(boards)) => (None, Some(boards)),
            _ => (None, None),
        };
        let details = detail
            .into_iter()
            .chain(reason.map(|reason| ("reason", json!(reason))))
            .chain(projects.map(|projects| ("projects", json!(projects))))
            .chain(boards.map(|boards| ("boards", json!(boards))));
        let mut response = error_response(status, error.code(), &error.to_string(), details);
        response.extensions_mut().insert(error.reason());
        let headers = response.headers_mut();
        if matches!(
            error,
            Error::Unauthenticated | Error::NoToken | Error::TokenRefused
        ) {
            headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if let Some(seconds) = error.retry_after() {
            headers.insert(header::RETRY_AFTER, seconds.into());
        }
        response
    }
}

/// Who is calling, from `Authorization: Bearer <token>`, and what they ask for in the query: a tuple of the
/// structs that the handler reads, `Caller<(Filter, PageRequest)>`. Every handler takes one, so that a
/// parameter that it does not know is refused everywhere, also where there are none.
pub struct Caller<Q = ()> {
    pub actor: Actor,
    /// None for a person's token, if there ever is one.
    pub asker: Option<Asker>,
    pub credential: Credential,
    pub query: Q,
}

impl<Q: Asks + Send> FromRequestParts<App> for Caller<Q> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> ApiResult<Self> {
        let Caller {
            actor,
            asker,
            credential,
            query: (),
        } = Caller::admitted(parts, app).await?;
        Ok(Self {
            actor,
            asker,
            credential,
            query: Q::of(&parts.uri)?,
        })
    }
}

impl Caller {
    /// Who it is alone, whatever the address has besides.
    pub async fn admitted(parts: &Parts, app: &App) -> ApiResult<Self> {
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
            query: (),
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
            Err(rejection) => Err(unread(rejection.status(), rejection.body_text())),
        }
    }
}

/// A JSON body that may be left out, whatever type it says that it has.
pub struct OptionalBody<T>(pub T);

impl<T: DeserializeOwned + Default> FromRequest<App> for OptionalBody<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, app: &App) -> ApiResult<Self> {
        let body = Bytes::from_request(request, app)
            .await
            .map_err(|rejection| unread(rejection.status(), rejection.body_text()))?;
        if body.is_empty() {
            return Ok(Self(T::default()));
        }
        match serde_json::from_slice(&body) {
            Ok(value) => Ok(Self(value)),
            Err(error) => Err(Error::BadRequest(error.to_string()).into()),
        }
    }
}

/// Why a body was not taken.
fn unread(status: StatusCode, why: String) -> ApiError {
    ApiError(if status == StatusCode::PAYLOAD_TOO_LARGE {
        let most = MAX_BODY / 1024 / 1024;
        Error::TooLarge(format!("the body of a request can have at most {most} MB"))
    } else {
        Error::BadRequest(why)
    })
}
