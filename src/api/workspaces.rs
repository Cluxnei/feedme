use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiResult, Body, Caller};
use crate::page::{Page, PageRequest};
use crate::service::members::{self, Member, Removed};
use crate::service::usage::{self, Standing};
use crate::service::workspaces::{self, Workspace};
use crate::service::{Role, agents};
use crate::{App, Error};

pub fn router() -> Router<App> {
    Router::new()
        .route("/workspaces", get(list))
        .route("/workspaces/{ws}", get(show).patch(rename))
        .route("/workspaces/{ws}/members", get(list_members))
        .route(
            "/workspaces/{ws}/members/{username}",
            get(show_member)
                .put(set_member)
                .patch(set_member_role)
                .delete(remove_member),
        )
}

/// The calling agent and the workspace it lives in.
pub async fn me(State(app): State<App>, caller: Caller) -> ApiResult<Json<Value>> {
    let current = app.call(move |app| agents::current(app, &caller.actor));
    let (agent, workspace) = current.await?.ok_or(Error::Unauthenticated)?;
    Ok(Json(json!({ "agent": agent, "workspace": workspace })))
}

/// How far the calling agent and its workspace are from their limits.
pub async fn my_limits(State(app): State<App>, caller: Caller) -> ApiResult<Json<Standing>> {
    let standing = app.call(move |app| {
        let (_, ws) = agents::current(app, &caller.actor)?.ok_or(Error::Unauthenticated)?;
        usage::standing(app, &caller.actor, &ws)
    });
    Ok(Json(standing.await?))
}

async fn list(
    State(app): State<App>,
    Caller {
        actor,
        query: (page,),
        ..
    }: Caller<(PageRequest,)>,
) -> ApiResult<Json<Page<Workspace>>> {
    let list = app.call(move |app| workspaces::list(app, &actor, &page));
    Ok(Json(list.await?))
}

async fn show(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
) -> ApiResult<Json<Workspace>> {
    let access = app.call(move |app| workspaces::get(app, &caller.actor, &ws));
    Ok(Json(access.await?.workspace))
}

#[derive(Deserialize)]
struct Rename {
    name: String,
}

async fn rename(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Body(body): Body<Rename>,
) -> ApiResult<Json<Workspace>> {
    let renamed = app.call(move |app| workspaces::rename(app, &caller.actor, &ws, &body.name));
    Ok(Json(renamed.await?))
}

async fn list_members(
    State(app): State<App>,
    Caller {
        actor,
        query: (page,),
        ..
    }: Caller<(PageRequest,)>,
    Path(ws): Path<String>,
) -> ApiResult<Json<Page<Member>>> {
    let list = app.call(move |app| members::list(app, &actor, &ws, &page));
    Ok(Json(list.await?))
}

async fn show_member(
    State(app): State<App>,
    caller: Caller,
    Path((ws, username)): Path<(String, String)>,
) -> ApiResult<Json<Member>> {
    let member = app.call(move |app| members::get(app, &caller.actor, &ws, &username));
    Ok(Json(member.await?))
}

#[derive(Deserialize)]
struct SetMember {
    role: Role,
}

async fn set_member(
    State(app): State<App>,
    caller: Caller,
    Path((ws, username)): Path<(String, String)>,
    Body(body): Body<SetMember>,
) -> ApiResult<Json<Member>> {
    let set = app.call(move |app| members::set(app, &caller.actor, &ws, &username, body.role));
    Ok(Json(set.await?))
}

async fn set_member_role(
    State(app): State<App>,
    caller: Caller,
    Path((ws, username)): Path<(String, String)>,
    Body(body): Body<SetMember>,
) -> ApiResult<Json<Member>> {
    let set = app.call(move |app| members::set_role(app, &caller.actor, &ws, &username, body.role));
    Ok(Json(set.await?))
}

async fn remove_member(
    State(app): State<App>,
    caller: Caller,
    Path((ws, username)): Path<(String, String)>,
) -> ApiResult<Json<Removed>> {
    let removed = app.call(move |app| members::remove(app, &caller.actor, &ws, &username));
    Ok(Json(removed.await?))
}
