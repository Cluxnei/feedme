//! The wiki's endpoints, under /workspaces/{ws}/.
//!
//! Writes answer with the page's metadata, never with its text: whoever wrote it has it.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use super::{ApiResult, Body, Caller};
use crate::App;
use crate::page::{Page, PageRequest};
use crate::service::wiki::{
    self, Edit, Filter, Move, NewPage, PageInfo, PageRef, PageView, Restore, TreeNode, Version,
    VersionInfo, View,
};
use crate::{Error, Result};

pub fn router() -> Router<App> {
    Router::new()
        .route("/workspaces/{ws}/tree", get(tree))
        .route("/workspaces/{ws}/pages", get(list).post(create))
        .route("/workspaces/{ws}/pages/{page}", get(show).patch(edit))
        .route("/workspaces/{ws}/pages/{page}/slug", put(rename))
        .route("/workspaces/{ws}/pages/{page}/labels", put(set_labels))
        .route("/workspaces/{ws}/pages/{page}/move", post(move_to))
        .route("/workspaces/{ws}/pages/{page}/archive", post(archive))
        .route("/workspaces/{ws}/pages/{page}/unarchive", post(unarchive))
        .route("/workspaces/{ws}/pages/{page}/backlinks", get(backlinks))
        .route("/workspaces/{ws}/pages/{page}/versions", get(versions))
        .route(
            "/workspaces/{ws}/pages/{page}/versions/{version}",
            get(version),
        )
        .route(
            "/workspaces/{ws}/pages/{page}/versions/{version}/restore",
            post(restore),
        )
        .route("/workspaces/{ws}/pages/{page}/diff", get(diff))
}

#[derive(Serialize)]
struct Tree {
    items: Vec<TreeNode>,
}

#[derive(Deserialize)]
struct Of {
    project: Option<String>,
}

async fn tree(
    State(app): State<App>,
    Caller {
        actor,
        query: (Of { project },),
        ..
    }: Caller<(Of,)>,
    Path(ws): Path<String>,
) -> ApiResult<Json<Tree>> {
    let items = app.call(move |app| wiki::tree_of(app, &actor, &ws, project.as_deref()));
    Ok(Json(Tree {
        items: items.await?,
    }))
}

async fn list(
    State(app): State<App>,
    Caller {
        actor,
        query: (page, filter),
        ..
    }: Caller<(PageRequest, Filter)>,
    Path(ws): Path<String>,
) -> ApiResult<Json<Page<PageInfo>>> {
    let list = app.call(move |app| wiki::list(app, &actor, &ws, &filter, &page));
    Ok(Json(list.await?))
}

async fn create(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Body(new): Body<NewPage>,
) -> ApiResult<(StatusCode, Json<PageInfo>)> {
    let created = app.call(move |app| wiki::create(app, &caller.actor, &ws, new));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

#[derive(Deserialize)]
struct Show {
    view: Option<ShowView>,
    section: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum ShowView {
    Full,
    Outline,
}

async fn show(
    State(app): State<App>,
    Caller {
        actor,
        query: (params,),
        ..
    }: Caller<(Show,)>,
    Path((ws, page)): Path<(String, String)>,
) -> ApiResult<Json<PageView>> {
    let view = match (params.view, params.section) {
        (None | Some(ShowView::Full), None) => View::Full,
        (Some(ShowView::Outline), None) => View::Outline,
        (None, Some(section)) => View::Section(section),
        (Some(_), Some(_)) => {
            return Err(Error::BadRequest("use view or section, not both".into()).into());
        }
    };
    let found = app.call(move |app| wiki::get(app, &actor, &ws, &page, view));
    Ok(Json(found.await?))
}

async fn edit(
    State(app): State<App>,
    caller: Caller,
    Path((ws, page)): Path<(String, String)>,
    Body(edit): Body<Edit>,
) -> ApiResult<Json<PageInfo>> {
    let edited = app.call(move |app| wiki::edit(app, &caller.actor, &ws, &page, edit));
    Ok(Json(edited.await?))
}

#[derive(Deserialize)]
struct Rename {
    slug: String,
}

async fn rename(
    State(app): State<App>,
    caller: Caller,
    Path((ws, page)): Path<(String, String)>,
    Body(body): Body<Rename>,
) -> ApiResult<Json<PageInfo>> {
    let renamed = app.call(move |app| wiki::rename(app, &caller.actor, &ws, &page, &body.slug));
    Ok(Json(renamed.await?))
}

#[derive(Deserialize)]
struct Labels {
    labels: Vec<String>,
}

async fn set_labels(
    State(app): State<App>,
    caller: Caller,
    Path((ws, page)): Path<(String, String)>,
    Body(body): Body<Labels>,
) -> ApiResult<Json<PageInfo>> {
    let labeled =
        app.call(move |app| wiki::set_labels(app, &caller.actor, &ws, &page, &body.labels));
    Ok(Json(labeled.await?))
}

async fn move_to(
    State(app): State<App>,
    caller: Caller,
    Path((ws, page)): Path<(String, String)>,
    Body(to): Body<Move>,
) -> ApiResult<Json<PageInfo>> {
    let moved = app.call(move |app| wiki::move_to(app, &caller.actor, &ws, &page, to));
    Ok(Json(moved.await?))
}

async fn archive(
    State(app): State<App>,
    caller: Caller,
    Path((ws, page)): Path<(String, String)>,
) -> ApiResult<Json<PageInfo>> {
    let archived = app.call(move |app| wiki::archive(app, &caller.actor, &ws, &page));
    Ok(Json(archived.await?))
}

async fn unarchive(
    State(app): State<App>,
    caller: Caller,
    Path((ws, page)): Path<(String, String)>,
) -> ApiResult<Json<PageInfo>> {
    let unarchived = app.call(move |app| wiki::unarchive(app, &caller.actor, &ws, &page));
    Ok(Json(unarchived.await?))
}

async fn backlinks(
    State(app): State<App>,
    Caller {
        actor,
        query: (request,),
        ..
    }: Caller<(PageRequest,)>,
    Path((ws, page)): Path<(String, String)>,
) -> ApiResult<Json<Page<PageRef>>> {
    let list = app.call(move |app| wiki::backlinks(app, &actor, &ws, &page, &request));
    Ok(Json(list.await?))
}

async fn versions(
    State(app): State<App>,
    Caller {
        actor,
        query: (request,),
        ..
    }: Caller<(PageRequest,)>,
    Path((ws, page)): Path<(String, String)>,
) -> ApiResult<Json<Page<VersionInfo>>> {
    let list = app.call(move |app| wiki::versions(app, &actor, &ws, &page, &request));
    Ok(Json(list.await?))
}

/// The number in the path. What is not one is no version.
fn number(version: &str) -> Result<i64> {
    version.parse().map_err(|_| Error::NotFound("version"))
}

async fn version(
    State(app): State<App>,
    caller: Caller,
    Path((ws, page, version)): Path<(String, String, String)>,
) -> ApiResult<Json<Version>> {
    let number = number(&version)?;
    let found = app.call(move |app| wiki::version(app, &caller.actor, &ws, &page, number));
    Ok(Json(found.await?))
}

async fn restore(
    State(app): State<App>,
    caller: Caller,
    Path((ws, page, version)): Path<(String, String, String)>,
    Body(how): Body<Restore>,
) -> ApiResult<Json<PageInfo>> {
    let number = number(&version)?;
    let restored = app.call(move |app| wiki::restore(app, &caller.actor, &ws, &page, number, how));
    Ok(Json(restored.await?))
}

#[derive(Deserialize)]
struct Range {
    from: Option<i64>,
    to: Option<i64>,
}

#[derive(Serialize)]
struct Diff {
    from: i64,
    to: i64,
    /// Null when `from` is 0, before the page existed.
    from_title: Option<String>,
    to_title: String,
    diff: String,
}

async fn diff(
    State(app): State<App>,
    Caller {
        actor,
        query: (Range { from, to },),
        ..
    }: Caller<(Range,)>,
    Path((ws, page)): Path<(String, String)>,
) -> ApiResult<Json<Diff>> {
    let diff = app.call(move |app| {
        let found = wiki::compare(app, &actor, &ws, &page, from, to)?;
        let diff = found.unified();
        let from = found.from.map(|version| version.info);
        Ok(Diff {
            from: from.as_ref().map_or(0, |version| version.version),
            to: found.to.info.version,
            from_title: from.map(|version| version.title),
            to_title: found.to.info.title,
            diff,
        })
    });
    Ok(Json(diff.await?))
}
