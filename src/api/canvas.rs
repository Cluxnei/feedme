//! The endpoints of canvases, under /workspaces/{ws}/.
//!
//! The body of a frame is code that somebody wrote. It is only ever a string in JSON here, never an answer of its own that a
//! browser could take for a page of this server.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use serde::Deserialize;

use super::{ApiResult, Body, Caller};
use crate::page::{Page, PageRequest};
use crate::service::board::cards::Card;
use crate::service::board::frames as links;
use crate::service::canvas::comments::{
    self, CommentPatch, NewComment, State as CommentState, Thread,
};
use crate::service::canvas::frames::{self, Frame, FramePatch, FrameView, NewFrame};
use crate::service::canvas::versions::{self, Publish, Version, VersionInfo};
use crate::service::canvas::{self, Canvas, CanvasPatch, Filter, NewCanvas};
use crate::service::wiki::Restore;
use crate::{App, Error, Result};

pub fn router() -> Router<App> {
    Router::new()
        .route("/workspaces/{ws}/canvases", get(list).post(create))
        .route(
            "/workspaces/{ws}/canvases/{canvas}",
            get(show).patch(update),
        )
        .route(
            "/workspaces/{ws}/canvases/{canvas}/frames",
            get(list_frames).post(create_frame),
        )
        .route(
            "/workspaces/{ws}/frames/{frame}",
            get(show_frame).patch(update_frame),
        )
        .route(
            "/workspaces/{ws}/frames/{frame}/versions",
            get(list_versions).post(publish),
        )
        .route(
            "/workspaces/{ws}/frames/{frame}/versions/{version}",
            get(show_version),
        )
        .route(
            "/workspaces/{ws}/frames/{frame}/versions/{version}/restore",
            post(restore),
        )
        .route(
            "/workspaces/{ws}/frames/{frame}/comments",
            get(list_comments).post(create_comment),
        )
        .route(
            "/workspaces/{ws}/frames/{frame}/comments/{comment}",
            patch(update_comment),
        )
        .route(
            "/workspaces/{ws}/cards/{card}/frames/{frame}",
            put(link_frame).delete(unlink_frame),
        )
}

async fn list(
    State(app): State<App>,
    Caller {
        actor,
        query: (page, filter),
        ..
    }: Caller<(PageRequest, Filter)>,
    Path(ws): Path<String>,
) -> ApiResult<Json<Page<Canvas>>> {
    let list = app.call(move |app| canvas::list(app, &actor, &ws, &filter, &page));
    Ok(Json(list.await?))
}

async fn create(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Body(new): Body<NewCanvas>,
) -> ApiResult<(StatusCode, Json<Canvas>)> {
    let created = app.call(move |app| canvas::create(app, &caller.actor, &ws, new));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

async fn show(
    State(app): State<App>,
    caller: Caller,
    Path((ws, canvas)): Path<(String, String)>,
) -> ApiResult<Json<Canvas>> {
    let found = app.call(move |app| canvas::get(app, &caller.actor, &ws, &canvas));
    Ok(Json(found.await?))
}

async fn update(
    State(app): State<App>,
    caller: Caller,
    Path((ws, canvas)): Path<(String, String)>,
    Body(patch): Body<CanvasPatch>,
) -> ApiResult<Json<Canvas>> {
    let updated = app.call(move |app| canvas::update(app, &caller.actor, &ws, &canvas, patch));
    Ok(Json(updated.await?))
}

#[derive(Deserialize)]
struct Which {
    #[serde(default)]
    archived: bool,
}

async fn list_frames(
    State(app): State<App>,
    Caller {
        actor,
        query: (page, Which { archived }),
        ..
    }: Caller<(PageRequest, Which)>,
    Path((ws, canvas)): Path<(String, String)>,
) -> ApiResult<Json<Page<Frame>>> {
    let list = app.call(move |app| frames::list(app, &actor, &ws, &canvas, archived, &page));
    Ok(Json(list.await?))
}

async fn create_frame(
    State(app): State<App>,
    caller: Caller,
    Path((ws, canvas)): Path<(String, String)>,
    Body(new): Body<NewFrame>,
) -> ApiResult<(StatusCode, Json<Frame>)> {
    let created = app.call(move |app| frames::create(app, &caller.actor, &ws, &canvas, new));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum View {
    #[default]
    Compact,
    /// With its body.
    Full,
}

#[derive(Deserialize)]
struct Shape {
    #[serde(default)]
    view: View,
}

async fn show_frame(
    State(app): State<App>,
    Caller {
        actor,
        query: (Shape { view },),
        ..
    }: Caller<(Shape,)>,
    Path((ws, frame)): Path<(String, String)>,
) -> ApiResult<Json<FrameView>> {
    let body = matches!(view, View::Full);
    let found = app.call(move |app| frames::get(app, &actor, &ws, &frame, body));
    Ok(Json(found.await?))
}

async fn update_frame(
    State(app): State<App>,
    caller: Caller,
    Path((ws, frame)): Path<(String, String)>,
    Body(patch): Body<FramePatch>,
) -> ApiResult<Json<Frame>> {
    let updated = app.call(move |app| frames::update(app, &caller.actor, &ws, &frame, patch));
    Ok(Json(updated.await?))
}

async fn list_versions(
    State(app): State<App>,
    Caller {
        actor,
        query: (page,),
        ..
    }: Caller<(PageRequest,)>,
    Path((ws, frame)): Path<(String, String)>,
) -> ApiResult<Json<Page<VersionInfo>>> {
    let list = app.call(move |app| versions::versions(app, &actor, &ws, &frame, &page));
    Ok(Json(list.await?))
}

/// Answers with everything about the frame but its body: whoever published it has it.
async fn publish(
    State(app): State<App>,
    caller: Caller,
    Path((ws, frame)): Path<(String, String)>,
    Body(new): Body<Publish>,
) -> ApiResult<Json<Frame>> {
    let published = app.call(move |app| versions::publish(app, &caller.actor, &ws, &frame, new));
    Ok(Json(published.await?))
}

/// The number in the path. What is not one is no version.
fn number(version: &str) -> Result<i64> {
    version.parse().map_err(|_| Error::NotFound("version"))
}

async fn show_version(
    State(app): State<App>,
    caller: Caller,
    Path((ws, frame, version)): Path<(String, String, String)>,
) -> ApiResult<Json<Version>> {
    let number = number(&version)?;
    let found = app.call(move |app| versions::version(app, &caller.actor, &ws, &frame, number));
    Ok(Json(found.await?))
}

async fn restore(
    State(app): State<App>,
    caller: Caller,
    Path((ws, frame, version)): Path<(String, String, String)>,
    Body(how): Body<Restore>,
) -> ApiResult<Json<Frame>> {
    let number = number(&version)?;
    let restored =
        app.call(move |app| versions::restore(app, &caller.actor, &ws, &frame, number, how));
    Ok(Json(restored.await?))
}

#[derive(Deserialize)]
struct Of {
    state: Option<CommentState>,
}

async fn list_comments(
    State(app): State<App>,
    Caller {
        actor,
        query: (page, Of { state }),
        ..
    }: Caller<(PageRequest, Of)>,
    Path((ws, frame)): Path<(String, String)>,
) -> ApiResult<Json<Page<Thread>>> {
    let list = app.call(move |app| comments::list(app, &actor, &ws, &frame, state, &page));
    Ok(Json(list.await?))
}

async fn create_comment(
    State(app): State<App>,
    caller: Caller,
    Path((ws, frame)): Path<(String, String)>,
    Body(new): Body<NewComment>,
) -> ApiResult<(StatusCode, Json<Thread>)> {
    let created = app.call(move |app| comments::create(app, &caller.actor, &ws, &frame, new));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

async fn update_comment(
    State(app): State<App>,
    caller: Caller,
    Path((ws, frame, comment)): Path<(String, String, String)>,
    Body(patch): Body<CommentPatch>,
) -> ApiResult<Json<Thread>> {
    let updated =
        app.call(move |app| comments::update(app, &caller.actor, &ws, &frame, &comment, patch));
    Ok(Json(updated.await?))
}

async fn link_frame(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card, frame)): Path<(String, String, String)>,
) -> ApiResult<Json<Card>> {
    let linked = app.call(move |app| links::link(app, &caller.actor, &ws, &card, &frame));
    Ok(Json(linked.await?))
}

async fn unlink_frame(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card, frame)): Path<(String, String, String)>,
) -> ApiResult<Json<Card>> {
    let unlinked = app.call(move |app| links::unlink(app, &caller.actor, &ws, &card, &frame));
    Ok(Json(unlinked.await?))
}
