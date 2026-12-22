//! Files, under /workspaces/{ws}/: on a card, on a page, and on their own.

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use super::{ApiResult, Caller, Params};
use crate::page::{Page, PageRequest};
use crate::service::attachments::{self, Attachment, Owner};
use crate::{App, files};

pub fn router() -> Router<App> {
    Router::new()
        .route(
            "/workspaces/{ws}/cards/{card}/attachments",
            post(attach_to_card).get(list_of_card),
        )
        .route(
            "/workspaces/{ws}/pages/{page}/attachments",
            post(attach_to_page).get(list_of_page),
        )
        .route("/workspaces/{ws}/attachments", get(list))
        .route(
            "/workspaces/{ws}/attachments/{id}",
            get(show).delete(remove),
        )
        .route("/workspaces/{ws}/attachments/{id}/content", get(content))
}

#[derive(Deserialize)]
struct Name {
    name: String,
}

type Attached = ApiResult<(StatusCode, Json<Attachment>)>;

async fn attach_to_card(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card)): Path<(String, String)>,
    Params(Name { name }): Params<Name>,
    headers: HeaderMap,
    body: Body,
) -> Attached {
    let owner = Owner::Card(card);
    let attached = files::receive(&app, caller.actor, ws, owner, name, &headers, body);
    Ok((StatusCode::CREATED, Json(attached.await?)))
}

async fn attach_to_page(
    State(app): State<App>,
    caller: Caller,
    Path((ws, page)): Path<(String, String)>,
    Params(Name { name }): Params<Name>,
    headers: HeaderMap,
    body: Body,
) -> Attached {
    let owner = Owner::Page(page);
    let attached = files::receive(&app, caller.actor, ws, owner, name, &headers, body);
    Ok((StatusCode::CREATED, Json(attached.await?)))
}

type List = ApiResult<Json<Page<Attachment>>>;

async fn list_from(
    app: App,
    caller: Caller,
    ws: String,
    owner: Option<Owner>,
    page: PageRequest,
) -> List {
    let list =
        app.call(move |app| attachments::list(app, &caller.actor, &ws, owner.as_ref(), &page));
    Ok(Json(list.await?))
}

async fn list(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Params(page): Params<PageRequest>,
) -> List {
    list_from(app, caller, ws, None, page).await
}

async fn list_of_card(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card)): Path<(String, String)>,
    Params(page): Params<PageRequest>,
) -> List {
    list_from(app, caller, ws, Some(Owner::Card(card)), page).await
}

async fn list_of_page(
    State(app): State<App>,
    caller: Caller,
    Path((ws, wiki_page)): Path<(String, String)>,
    Params(page): Params<PageRequest>,
) -> List {
    list_from(app, caller, ws, Some(Owner::Page(wiki_page)), page).await
}

async fn show(
    State(app): State<App>,
    caller: Caller,
    Path((ws, id)): Path<(String, String)>,
) -> ApiResult<Json<Attachment>> {
    let found = app.call(move |app| attachments::get(app, &caller.actor, &ws, &id));
    Ok(Json(found.await?))
}

async fn content(
    State(app): State<App>,
    caller: Caller,
    Path((ws, id)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
) -> ApiResult<Response> {
    Ok(files::serve(app, caller.actor, ws, id, &method, &headers).await?)
}

async fn remove(
    State(app): State<App>,
    caller: Caller,
    Path((ws, id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    app.call(move |app| attachments::remove(app, &caller.actor, &ws, &id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
