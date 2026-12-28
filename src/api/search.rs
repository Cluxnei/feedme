use axum::extract::{Path, State};
use axum::{Json, Router, routing::get};
use serde::Deserialize;

use super::{ApiResult, Caller};
use crate::App;
use crate::page::{Page, PageRequest};
use crate::service::search::{self, Hit, Narrow};

pub fn router() -> Router<App> {
    Router::new().route("/workspaces/{ws}/search", get(find))
}

#[derive(Deserialize)]
struct Query {
    q: String,
    kind: Option<String>,
    project: Option<String>,
}

async fn find(
    State(app): State<App>,
    Caller {
        actor,
        query: (query, page),
        ..
    }: Caller<(Query, PageRequest)>,
    Path(ws): Path<String>,
) -> ApiResult<Json<Page<Hit>>> {
    let found = app.call(move |app| {
        let narrow = Narrow {
            kind: query.kind.as_deref(),
            project: query.project.as_deref(),
        };
        search::search(app, &actor, &ws, &query.q, narrow, &page)
    });
    Ok(Json(found.await?))
}
