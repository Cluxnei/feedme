//! The board's endpoints, under /workspaces/{ws}/.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{ApiResult, Body, Caller, OptionalBody};
use crate::page::{Page, PageRequest};
use crate::service::board::boards::{self, Board, Column, ColumnPatch, NewBoard, NewColumn, Which};
use crate::service::board::cards::{self, Card, CardFilter, CardPatch, NewCard, Summary};
use crate::service::board::claims::{self, Claim, ClaimRequest};
use crate::service::board::comments::{self, Comment};
use crate::service::board::mentions::{self, Mention};
use crate::service::board::pages;
use crate::{App, Error};

pub fn router() -> Router<App> {
    Router::new()
        .route(
            "/workspaces/{ws}/boards",
            get(list_boards).post(create_board),
        )
        .route(
            "/workspaces/{ws}/boards/{board}",
            get(show_board).patch(update_board),
        )
        .route(
            "/workspaces/{ws}/boards/{board}/columns",
            post(create_column),
        )
        .route(
            "/workspaces/{ws}/boards/{board}/columns/{column}",
            patch(update_column).delete(delete_column),
        )
        .route(
            "/workspaces/{ws}/card-prefix",
            get(show_prefix).put(set_prefix),
        )
        .route("/workspaces/{ws}/cards", get(list_cards).post(create_card))
        // Not a card's key, which always has a number.
        .route("/workspaces/{ws}/cards/claim", post(claim))
        .route(
            "/workspaces/{ws}/cards/{card}",
            get(show_card).patch(update_card),
        )
        .route("/workspaces/{ws}/cards/{card}/heartbeat", post(heartbeat))
        .route("/workspaces/{ws}/cards/{card}/release", post(release))
        .route("/workspaces/{ws}/cards/{card}/complete", post(complete))
        .route(
            "/workspaces/{ws}/cards/{card}/blockers/{blocker}",
            put(add_blocker).delete(remove_blocker),
        )
        .route(
            "/workspaces/{ws}/cards/{card}/pages/{page}",
            put(link_page).delete(unlink_page),
        )
        .route("/workspaces/{ws}/cards/{card}/mentions", get(list_mentions))
        .route(
            "/workspaces/{ws}/cards/{card}/comments",
            get(list_comments).post(create_comment),
        )
        .route(
            "/workspaces/{ws}/cards/{card}/comments/{comment}",
            patch(edit_comment),
        )
}

async fn list_boards(
    State(app): State<App>,
    Caller {
        actor,
        query: (which, page),
        ..
    }: Caller<(Which, PageRequest)>,
    Path(ws): Path<String>,
) -> ApiResult<Json<Page<Board>>> {
    let list = app.call(move |app| boards::list(app, &actor, &ws, which, &page));
    Ok(Json(list.await?))
}

async fn create_board(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Body(new): Body<NewBoard>,
) -> ApiResult<(StatusCode, Json<Board>)> {
    let created = app.call(move |app| boards::create(app, &caller.actor, &ws, new));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

async fn show_board(
    State(app): State<App>,
    Caller {
        actor,
        query: (Of { project },),
        ..
    }: Caller<(Of,)>,
    Path((ws, board)): Path<(String, String)>,
) -> ApiResult<Json<Board>> {
    let found =
        app.call(move |app| boards::get_in(app, &actor, &ws, project.as_deref(), Some(&board)));
    Ok(Json(found.await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BoardPatch {
    name: Option<String>,
    archived: Option<bool>,
    /// To move it to, with what it is called there if `name` is given too.
    project: Option<String>,
}

async fn update_board(
    State(app): State<App>,
    caller: Caller,
    Path((ws, board)): Path<(String, String)>,
    Body(patch): Body<BoardPatch>,
) -> ApiResult<Json<Board>> {
    let updated = app.call(move |app| match (patch.name, patch.archived, patch.project) {
        (name, None, Some(project)) => {
            boards::move_to(app, &caller.actor, &ws, &board, &project, name.as_deref())
        }
        (Some(name), None, None) => boards::rename(app, &caller.actor, &ws, &board, &name),
        (None, Some(archived), None) => boards::set_archived(app, &caller.actor, &ws, &board, archived),
        _ => Err(Error::BadRequest(
            "give name or archived, one at a time, or project, with a name if it needs another there".into(),
        )),
    });
    Ok(Json(updated.await?))
}

async fn create_column(
    State(app): State<App>,
    caller: Caller,
    Path((ws, board)): Path<(String, String)>,
    Body(new): Body<NewColumn>,
) -> ApiResult<(StatusCode, Json<Column>)> {
    let created = app.call(move |app| boards::create_column(app, &caller.actor, &ws, &board, new));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

async fn update_column(
    State(app): State<App>,
    caller: Caller,
    Path((ws, board, column)): Path<(String, String, String)>,
    Body(patch): Body<ColumnPatch>,
) -> ApiResult<Json<Column>> {
    let updated =
        app.call(move |app| boards::update_column(app, &caller.actor, &ws, &board, &column, patch));
    Ok(Json(updated.await?))
}

async fn delete_column(
    State(app): State<App>,
    caller: Caller,
    Path((ws, board, column)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    app.call(move |app| boards::delete_column(app, &caller.actor, &ws, &board, &column))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The project whose prefix or board it is, for where there are several.
#[derive(Deserialize)]
struct Of {
    project: Option<String>,
}

async fn show_prefix(
    State(app): State<App>,
    Caller {
        actor,
        query: (Of { project },),
        ..
    }: Caller<(Of,)>,
    Path(ws): Path<String>,
) -> ApiResult<Json<Value>> {
    let prefix = app.call(move |app| boards::card_prefix_of(app, &actor, &ws, project.as_deref()));
    Ok(Json(json!({ "prefix": prefix.await? })))
}

#[derive(Deserialize)]
struct Prefix {
    prefix: String,
    project: Option<String>,
}

async fn set_prefix(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Body(body): Body<Prefix>,
) -> ApiResult<Json<Value>> {
    let set = app.call(move |app| {
        let project = body.project.as_deref();
        boards::set_card_prefix_of(app, &caller.actor, &ws, project, &body.prefix)
    });
    Ok(Json(json!({ "prefix": set.await? })))
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum View {
    #[default]
    Compact,
    Full,
}

#[derive(Deserialize)]
struct Shape {
    #[serde(default)]
    view: View,
}

async fn list_cards(
    State(app): State<App>,
    Caller {
        actor,
        query: (filter, Shape { view }, page),
        ..
    }: Caller<(CardFilter, Shape, PageRequest)>,
    Path(ws): Path<String>,
) -> ApiResult<Response> {
    let list = app.call(move |app| cards::list(app, &actor, &ws, &filter, &page));
    let list = list.await?;
    Ok(match view {
        View::Full => Json(list).into_response(),
        View::Compact => {
            let items: Vec<Summary> = list.items.iter().map(Card::summary).collect();
            Json(Page {
                items,
                next_cursor: list.next_cursor,
            })
            .into_response()
        }
    })
}

async fn create_card(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Body(new): Body<NewCard>,
) -> ApiResult<(StatusCode, Json<Card>)> {
    let created = app.call(move |app| cards::create(app, &caller.actor, &ws, new));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

/// A card read alone, with what only that answer has.
#[derive(Serialize)]
struct Shown {
    #[serde(flatten)]
    card: Card,
    /// The first of them. Its cursor goes on in `/mentions`.
    mentioned_in: Page<Mention>,
}

async fn show_card(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card)): Path<(String, String)>,
) -> ApiResult<Json<Shown>> {
    let found = app.call(move |app| {
        let card = cards::get(app, &caller.actor, &ws, &card)?;
        let some = PageRequest {
            limit: Some(20),
            cursor: None,
        };
        let mentioned_in = mentions::of_card(app, &caller.actor, &ws, &card.id, &some)?;
        Ok(Shown { card, mentioned_in })
    });
    Ok(Json(found.await?))
}

async fn list_mentions(
    State(app): State<App>,
    Caller {
        actor,
        query: (page,),
        ..
    }: Caller<(PageRequest,)>,
    Path((ws, card)): Path<(String, String)>,
) -> ApiResult<Json<Page<Mention>>> {
    let list = app.call(move |app| mentions::of_card(app, &actor, &ws, &card, &page));
    Ok(Json(list.await?))
}

async fn update_card(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card)): Path<(String, String)>,
    Body(patch): Body<CardPatch>,
) -> ApiResult<Json<Card>> {
    let updated = app.call(move |app| cards::update(app, &caller.actor, &ws, &card, patch));
    Ok(Json(updated.await?))
}

/// `card` is null when there is none to take.
async fn claim(
    State(app): State<App>,
    caller: Caller,
    Path(ws): Path<String>,
    Body(request): Body<ClaimRequest>,
) -> ApiResult<Json<Value>> {
    let claimed = app.call(move |app| claims::claim(app, &caller.actor, &ws, request));
    Ok(Json(json!({ "card": claimed.await? })))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lease {
    lease_seconds: Option<i64>,
}

async fn heartbeat(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card)): Path<(String, String)>,
    OptionalBody(Lease { lease_seconds }): OptionalBody<Lease>,
) -> ApiResult<Json<Claim>> {
    let renewed =
        app.call(move |app| claims::heartbeat(app, &caller.actor, &ws, &card, lease_seconds));
    Ok(Json(renewed.await?))
}

async fn release(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card)): Path<(String, String)>,
) -> ApiResult<Json<Card>> {
    let released = app.call(move |app| claims::release(app, &caller.actor, &ws, &card));
    Ok(Json(released.await?))
}

async fn complete(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card)): Path<(String, String)>,
) -> ApiResult<Json<Card>> {
    let completed = app.call(move |app| claims::complete(app, &caller.actor, &ws, &card));
    Ok(Json(completed.await?))
}

async fn add_blocker(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card, blocker)): Path<(String, String, String)>,
) -> ApiResult<Json<Card>> {
    let blocked = app.call(move |app| cards::add_blocker(app, &caller.actor, &ws, &card, &blocker));
    Ok(Json(blocked.await?))
}

async fn remove_blocker(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card, blocker)): Path<(String, String, String)>,
) -> ApiResult<Json<Card>> {
    let unblocked =
        app.call(move |app| cards::remove_blocker(app, &caller.actor, &ws, &card, &blocker));
    Ok(Json(unblocked.await?))
}

async fn link_page(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card, page)): Path<(String, String, String)>,
) -> ApiResult<Json<Card>> {
    let linked = app.call(move |app| pages::link(app, &caller.actor, &ws, &card, &page));
    Ok(Json(linked.await?))
}

async fn unlink_page(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card, page)): Path<(String, String, String)>,
) -> ApiResult<Json<Card>> {
    let unlinked = app.call(move |app| pages::unlink(app, &caller.actor, &ws, &card, &page));
    Ok(Json(unlinked.await?))
}

async fn list_comments(
    State(app): State<App>,
    Caller {
        actor,
        query: (page,),
        ..
    }: Caller<(PageRequest,)>,
    Path((ws, card)): Path<(String, String)>,
) -> ApiResult<Json<Page<Comment>>> {
    let list = app.call(move |app| comments::list(app, &actor, &ws, &card, &page));
    Ok(Json(list.await?))
}

#[derive(Deserialize)]
struct CommentBody {
    body: String,
}

async fn create_comment(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card)): Path<(String, String)>,
    Body(new): Body<CommentBody>,
) -> ApiResult<(StatusCode, Json<Comment>)> {
    let created = app.call(move |app| comments::create(app, &caller.actor, &ws, &card, new.body));
    Ok((StatusCode::CREATED, Json(created.await?)))
}

async fn edit_comment(
    State(app): State<App>,
    caller: Caller,
    Path((ws, card, comment)): Path<(String, String, String)>,
    Body(new): Body<CommentBody>,
) -> ApiResult<Json<Comment>> {
    let edited =
        app.call(move |app| comments::edit(app, &caller.actor, &ws, &card, &comment, new.body));
    Ok(Json(edited.await?))
}
