use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Json, Router, routing::post};

use super::{ApiResult, Body, Caller};
use crate::App;
use crate::service::reports::{self, NewReport, Receipt};

pub fn router() -> Router<App> {
    Router::new().route("/workspaces/{ws}/reports", post(create))
}

async fn create(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Body(new): Body<NewReport>,
) -> ApiResult<(StatusCode, Json<Receipt>)> {
    let created = app.call(move |app| reports::create(app, &caller.actor, &ws, new));
    Ok((StatusCode::CREATED, Json(created.await?)))
}
