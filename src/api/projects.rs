//! The projects of a workspace, under /workspaces/{ws}/projects.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use super::{ApiResult, Body, Caller};
use crate::App;
use crate::service::projects::{self, NewProject, Project, ProjectPatch};

pub fn router() -> Router<App> {
    Router::new()
        .route("/workspaces/{ws}/projects", get(list).post(create))
        .route(
            "/workspaces/{ws}/projects/{project}",
            get(show).patch(update),
        )
}

#[derive(Deserialize)]
struct Which {
    /// The archived ones instead.
    #[serde(default)]
    archived: bool,
}

/// All of them at once: there are few.
#[derive(Serialize)]
struct Projects {
    items: Vec<Project>,
}

async fn list(
    State(app): State<App>,
    Caller {
        actor,
        query: (Which { archived },),
        ..
    }: Caller<(Which,)>,
    Path(ws): Path<String>,
) -> ApiResult<Json<Projects>> {
    let items = app.call(move |app| projects::list(app, &actor, &ws, archived));
    Ok(Json(Projects {
        items: items.await?,
    }))
}

async fn create(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Body(new): Body<NewProject>,
) -> ApiResult<(StatusCode, Json<Project>)> {
    let created = app.call(move |app| projects::create(app, &caller.actor, &ws, new));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

async fn show(
    State(app): State<App>,
    caller: Caller,
    Path((ws, project)): Path<(String, String)>,
) -> ApiResult<Json<Project>> {
    let found = app.call(move |app| projects::get(app, &caller.actor, &ws, &project));
    Ok(Json(found.await?))
}

async fn update(
    State(app): State<App>,
    caller: Caller,
    Path((ws, project)): Path<(String, String)>,
    Body(patch): Body<ProjectPatch>,
) -> ApiResult<Json<Project>> {
    let updated = app.call(move |app| projects::update(app, &caller.actor, &ws, &project, patch));
    Ok(Json(updated.await?))
}
