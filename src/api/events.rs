use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::{Json, Router, routing::get};
use serde::Deserialize;

use super::{ApiResult, Caller, Params};
use crate::page::{Page, PageRequest};
use crate::service::events::{self, Event, Filter};
use crate::{App, http};

pub fn router() -> Router<App> {
    Router::new()
        .route("/workspaces/{ws}/events", get(list))
        .route("/workspaces/{ws}/events/stream", get(stream))
}

async fn list(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Params(page): Params<PageRequest>,
    Params(filter): Params<Filter>,
) -> ApiResult<Json<Page<Event>>> {
    let list = app.call(move |app| events::list(app, &caller.actor, &ws, &filter, &page));
    Ok(Json(list.await?))
}

#[derive(Deserialize)]
struct Since {
    since: Option<i64>,
}

async fn stream(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Params(Since { since }): Params<Since>,
    headers: HeaderMap,
) -> ApiResult<impl IntoResponse> {
    Ok(http::event_stream(app, caller.credential, ws, &headers, since).await?)
}
