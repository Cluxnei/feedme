use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::{Json, Router, routing::get};
use serde::Deserialize;

use super::{ApiResult, Caller};
use crate::App;
use crate::http::{self, KeepAlive};
use crate::page::{Page, PageRequest};
use crate::service::events::{self, Event, Filter};

pub fn router() -> Router<App> {
    Router::new()
        .route("/workspaces/{ws}/events", get(list))
        .route("/workspaces/{ws}/events/stream", get(stream))
}

async fn list(
    State(app): State<App>,
    Caller {
        actor,
        query: (page, filter),
        ..
    }: Caller<(PageRequest, Filter)>,
    Path(ws): Path<String>,
) -> ApiResult<Json<Page<Event>>> {
    let list = app.call(move |app| events::list(app, &actor, &ws, &filter, &page));
    Ok(Json(list.await?))
}

#[derive(Deserialize)]
struct Since {
    since: Option<i64>,
}

async fn stream(
    State(app): State<App>,
    Caller {
        credential,
        query: (Since { since },),
        ..
    }: Caller<(Since,)>,
    Path(ws): Path<String>,
    headers: HeaderMap,
) -> ApiResult<impl IntoResponse> {
    Ok(http::event_stream(app, credential, ws, &headers, since, KeepAlive::Comment).await?)
}
