use axum::extract::{Path, State};
use axum::http::{Extensions, HeaderMap, StatusCode};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;

use super::{ApiResult, Body, Caller, Params};
use crate::App;
use crate::http::client_address;
use crate::page::{Page, PageRequest};
use crate::service::Role;
use crate::service::agents::{self, Agent};
use crate::service::codes::{self, Code};
use crate::service::tokens::{self, CreatedToken, Token};

pub fn router() -> Router<App> {
    Router::new()
        .route("/workspaces/{ws}/agents", get(list).post(create))
        .route(
            "/workspaces/{ws}/agents/{agent}",
            get(show).patch(update).delete(deactivate),
        )
        .route(
            "/workspaces/{ws}/agents/{agent}/tokens",
            get(list_tokens).post(create_token),
        )
        .route(
            "/workspaces/{ws}/agents/{agent}/tokens/{token}",
            delete(revoke_token),
        )
        .route(
            "/workspaces/{ws}/agents/{agent}/tokens/{token}/replace",
            post(replace_token),
        )
        .route("/workspaces/{ws}/agents/{agent}/codes", post(create_code))
        .route("/codes/exchange", post(exchange_code))
}

async fn list(
    State(app): State<App>,
    Caller {
        actor,
        query: (page,),
        ..
    }: Caller<(PageRequest,)>,
    Path(ws): Path<String>,
) -> ApiResult<Json<Page<Agent>>> {
    let list = app.call(move |app| agents::list(app, &actor, &ws, &page));
    Ok(Json(list.await?))
}

#[derive(Deserialize)]
struct Create {
    name: String,
    role: Role,
}

async fn create(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Body(body): Body<Create>,
) -> ApiResult<(StatusCode, Json<Agent>)> {
    let created =
        app.call(move |app| agents::create(app, &caller.actor, &ws, &body.name, body.role));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

async fn show(
    State(app): State<App>,
    caller: Caller,
    Path((ws, agent)): Path<(String, String)>,
) -> ApiResult<Json<Agent>> {
    let found = app.call(move |app| agents::get(app, &caller.actor, &ws, &agent));
    Ok(Json(found.await?))
}

#[derive(Deserialize)]
struct Update {
    role: Role,
}

async fn update(
    State(app): State<App>,
    caller: Caller,
    Path((ws, agent)): Path<(String, String)>,
    Body(body): Body<Update>,
) -> ApiResult<Json<Agent>> {
    let updated = app.call(move |app| agents::set_role(app, &caller.actor, &ws, &agent, body.role));
    Ok(Json(updated.await?))
}

async fn deactivate(
    State(app): State<App>,
    caller: Caller,
    Path((ws, agent)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    app.call(move |app| agents::deactivate(app, &caller.actor, &ws, &agent))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_tokens(
    State(app): State<App>,
    Caller {
        actor,
        query: (page,),
        ..
    }: Caller<(PageRequest,)>,
    Path((ws, agent)): Path<(String, String)>,
) -> ApiResult<Json<Page<Token>>> {
    let list = app.call(move |app| tokens::list(app, &actor, &ws, &agent, &page));
    Ok(Json(list.await?))
}

#[derive(Deserialize)]
struct CreateToken {
    label: String,
}

async fn create_token(
    State(app): State<App>,
    caller: Caller,
    Path((ws, agent)): Path<(String, String)>,
    Body(body): Body<CreateToken>,
) -> ApiResult<(StatusCode, Json<CreatedToken>)> {
    let created = app.call(move |app| tokens::create(app, &caller.actor, &ws, &agent, &body.label));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

async fn revoke_token(
    State(app): State<App>,
    caller: Caller,
    Path((ws, agent, token)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    app.call(move |app| tokens::revoke(app, &caller.actor, &ws, &agent, &token))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn replace_token(
    State(app): State<App>,
    caller: Caller,
    Path((ws, agent, token)): Path<(String, String, String)>,
) -> ApiResult<(StatusCode, Json<CreatedToken>)> {
    let created = app.call(move |app| tokens::replace(app, &caller.actor, &ws, &agent, &token));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

async fn create_code(
    State(app): State<App>,
    caller: Caller,
    Path((ws, agent)): Path<(String, String)>,
) -> ApiResult<(StatusCode, Json<Code>)> {
    let created = app.call(move |app| codes::create(app, &caller.actor, &ws, &agent));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

#[derive(Deserialize)]
struct Exchange {
    code: String,
}

/// The one call without a token: it is how to get one.
async fn exchange_code(
    State(app): State<App>,
    headers: HeaderMap,
    extensions: Extensions,
    _: Params<()>,
    Body(body): Body<Exchange>,
) -> ApiResult<(StatusCode, Json<CreatedToken>)> {
    let client = client_address(&app, &headers, &extensions);
    let created = app.call(move |app| codes::exchange(app, &body.code, &client));
    Ok((StatusCode::CREATED, Json(created.await?)))
}
