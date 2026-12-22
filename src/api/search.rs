use axum::extract::{Path, State};
use axum::{Json, Router, routing::get};
use serde::Deserialize;

use super::{ApiResult, Caller, Params};
use crate::App;
use crate::page::{Page, PageRequest};
use crate::service::search::{self, Hit};

pub fn router() -> Router<App> {
    Router::new().route("/workspaces/{ws}/search", get(find))
}

#[derive(Deserialize)]
struct Query {
    q: String,
    kind: Option<String>,
}

async fn find(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Params(query): Params<Query>,
    Params(page): Params<PageRequest>,
) -> ApiResult<Json<Page<Hit>>> {
    let found = app.call(move |app| {
        let kind = query.kind.as_deref();
        search::search(app, &caller.actor, &ws, &query.q, kind, &page)
    });
    Ok(Json(found.await?))
}
