//! The event stream of the pages (assets/live.js). The same as the API's, behind the cookie.

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::{Router, routing::get};
use serde::Deserialize;

use super::Session;
use crate::{App, api::ApiError, http};

pub fn router() -> Router<App> {
    Router::new().route("/w/{ws}/events", get(stream))
}

#[derive(Deserialize)]
struct Since {
    since: Option<i64>,
}

async fn stream(
    State(app): State<App>,
    session: Session,
    Path(ws): Path<String>,
    Query(Since { since }): Query<Since>,
    headers: HeaderMap,
) -> Response {
    // Errors as JSON: only the script sees them.
    http::event_stream(app, session.credential, ws, &headers, since)
        .await
        .map_err(ApiError)
        .into_response()
}
