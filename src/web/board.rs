//! The board and the card pages. Reading, and commenting.

use axum::extract::{Path, Query, State};
use axum::response::Redirect;
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::{CsrfForm, Cx, WebResult, activity, wiki};
use crate::page::{Page, PageRequest};
use crate::service::Role;
use crate::service::board::boards::{self, Board};
use crate::service::board::cards::{self, Card, Link};
use crate::service::board::comments::{self, Comment};
use crate::service::board::{Kind, Person, Priority};
use crate::service::events::{self, Event, Filter};
use crate::time::Timestamp;
use crate::ui::activity::{activity_item, activity_list};
use crate::ui::board::{self as view, priority};
use crate::ui::comment::{comment, comment_form};
use crate::ui::shell::{Nav, page_header};
use crate::ui::{
    CardLink, Status, Who, avatar, card_link, live_region, page_link, relative_time, status, tag,
};
use crate::{App, Result};

/// Cards shown in a column. More than that and nobody reads them; the count tells the rest.
const COLUMN_LIMIT: usize = 100;

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/board", get(show))
        .route("/w/{ws}/board/columns", get(columns))
        .route("/w/{ws}/cards/{card}", get(show_card).post(post_comment))
        .route("/w/{ws}/cards/{card}/content", get(card_content))
        .route("/w/{ws}/cards/{card}/history", get(card_history))
}

// ---- The board ----

#[derive(Deserialize)]
struct Which {
    /// The board's id. The first one if None.
    board: Option<String>,
}

async fn show(State(app): State<App>, cx: Cx, Query(which): Query<Which>) -> WebResult<Html> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let all = PageRequest {
        limit: Some(100),
        cursor: None,
    };
    let list = app.call(move |app| boards::list(app, &actor, &slug, &all));
    let list = list.await?.items;
    let (board, columns) = load_board(&app, &cx, which.board).await?;
    let url = |path: &str, board: &Board| format!("{}?board={}", cx.path(path), board.id);
    let content = html! {
        (page_header(&board.name, true))
        @if list.len() > 1 {
            nav.tabs aria-label="Boards" {
                @for other in &list {
                    a href=(url("board", other))
                      aria-current=[(other.id == board.id).then_some("page")] { (other.name) }
                }
            }
        }
        (live_region(&url("board/columns", &board), &["card", "column", "board"], columns))
    };
    Ok(cx.page(&board.name, Nav::Board, content))
}

async fn columns(State(app): State<App>, cx: Cx, Query(which): Query<Which>) -> WebResult<Html> {
    Ok(load_board(&app, &cx, which.board).await?.1)
}

async fn load_board(app: &App, cx: &Cx, board: Option<String>) -> WebResult<(Board, Html)> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let (board, cards) = app
        .call(move |app| cards::overview(app, &actor, &slug, board.as_deref(), COLUMN_LIMIT))
        .await?;
    let columns = view::board(html! {
        @for (column, cards) in board.columns.iter().zip(&cards) {
            (view::column(&column.id, &column.name, column.cards as usize, html! {
                @for card in cards { (board_card(cx.slug(), card)) }
                @if column.cards as usize > cards.len() {
                    p.muted { "e mais " (column.cards as usize - cards.len()) }
                } @else if cards.is_empty() {
                    p.muted.none { "Nenhum card" }
                }
            }))
        }
    });
    Ok((board, columns))
}

fn person(person: &Person) -> Who<'_> {
    match person.kind.as_str() {
        "agent" => Who::Agent(&person.name),
        _ => Who::Human(&person.name),
    }
}

fn state(card: &Card) -> Status {
    if card.column.kind == Kind::Done {
        Status::Done
    } else if card.claim.is_some() {
        Status::Working
    } else if card.pending_blockers().next().is_some() {
        Status::Blocked
    } else {
        Status::Open
    }
}

fn priority_words(value: Priority) -> Option<&'static str> {
    match value {
        Priority::None => None,
        Priority::Low => Some("baixa"),
        Priority::Medium => Some("média"),
        Priority::High => Some("alta"),
        Priority::Urgent => Some("urgente"),
    }
}

fn card_path(ws: &str, reference: &str) -> String {
    format!("/w/{ws}/cards/{reference}")
}

/// Cards that others, or a page, are linked to.
pub(super) fn card_links(ws: &str, links: &[Link]) -> Html {
    html! {
        ul.links {
            @for link in links {
                (card_link(&CardLink {
                    key: &link.key,
                    title: &link.title,
                    href: &card_path(ws, &link.key),
                    done: link.done,
                    archived: link.archived,
                }))
            }
        }
    }
}

fn board_card(ws: &str, card: &Card) -> Html {
    let labels: Vec<&str> = card.labels.iter().map(String::as_str).collect();
    let holder = card
        .claim
        .as_ref()
        .map(|claim| Who::Agent(&claim.agent.name));
    view::card(&view::Card {
        id: &card.id,
        key: &card.key,
        title: &card.title,
        href: &card_path(ws, &card.key),
        labels: &labels,
        priority: priority_words(card.priority).filter(|_| card.priority >= Priority::High),
        status: state(card),
        expired: card.expired_claim.is_some(),
        assignee: holder.or(card.assignee.as_ref().map(person)),
        comments: card.comments as usize,
        updated_at: card.updated_at,
    })
}

// ---- A card ----

#[derive(Deserialize)]
struct Older {
    /// Where an older page of comments starts.
    comments: Option<String>,
}

async fn show_card(
    State(app): State<App>,
    cx: Cx,
    Path((_, reference)): Path<(String, String)>,
    Query(older): Query<Older>,
) -> WebResult<Html> {
    let latest = older.comments.is_none();
    let loaded = load_card(&app, &cx, &reference, older.comments).await?;
    let card = &loaded.card;
    let path = cx.path(&format!("cards/{}", card.key));
    let content = content(&cx, &loaded);
    let content = html! {
        (page_header(&card.key, latest))
        @if latest {
            (live_region(&format!("{path}/content"), &["card", "column", "board", "page"], content))
        } @else {
            (content)
            p { a href=(path) { "Voltar aos comentários mais recentes" } }
        }
        @if cx.access.role >= Role::Member {
            (comment_form(&path, &cx.session.csrf))
        } @else {
            p.muted.card-section { "Leitores acompanham; comentar é para membros do workspace." }
        }
        section.card-section aria-label="Histórico" {
            h2 { "Histórico" }
            (live_region(&format!("{path}/history"), &["card"], history(&app, &cx, card).await?))
        }
    };
    Ok(cx.page(&format!("{} {}", card.key, card.title), Nav::Board, content))
}

async fn card_content(
    State(app): State<App>,
    cx: Cx,
    Path((_, reference)): Path<(String, String)>,
) -> WebResult<Html> {
    let loaded = load_card(&app, &cx, &reference, None).await?;
    Ok(content(&cx, &loaded))
}

async fn card_history(
    State(app): State<App>,
    cx: Cx,
    Path((_, reference)): Path<(String, String)>,
) -> WebResult<Html> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let card = app
        .call(move |app| cards::get(app, &actor, &slug, &reference))
        .await?;
    history(&app, &cx, &card).await
}

/// A card, a page of its comments, and their texts as HTML.
struct Loaded {
    card: Card,
    description: Html,
    comments: Page<Comment>,
    bodies: Vec<Html>,
}

async fn load_card(
    app: &App,
    cx: &Cx,
    reference: &str,
    older: Option<String>,
) -> WebResult<Loaded> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let reference = reference.to_owned();
    let page = PageRequest {
        limit: Some(50),
        cursor: older,
    };
    let loaded = app.call(move |app| {
        let card = cards::get(app, &actor, &slug, &reference)?;
        let comments = comments::list(app, &actor, &slug, &card.id, &page)?;
        // One by one: an unclosed code block in one must not swallow the links of the next.
        let render = |text: &str| wiki::render_body(app, &actor, &slug, text);
        Ok(Loaded {
            description: render(&card.description)?,
            bodies: comments
                .items
                .iter()
                .map(|item| render(&item.body))
                .collect::<Result<_>>()?,
            card,
            comments,
        })
    });
    Ok(loaded.await?)
}

/// Everything about the card but its history.
fn content(cx: &Cx, loaded: &Loaded) -> Html {
    let Loaded {
        card,
        description,
        comments,
        bodies,
    } = loaded;
    let links = |title: &str, links: &[Link]| {
        html! {
            @if !links.is_empty() {
                section.card-section {
                    h2 { (title) }
                    (card_links(cx.slug(), links))
                }
            }
        }
    };
    html! {
        article class={ "card-page" @if card.claim.is_some() { " working" } } {
            h2.card-heading { (card.title) }
            div.row {
                (status(state(card)))
                span.muted { (card.board.name) " › " (card.column.name) }
                @if card.archived_at.is_some() { (tag("arquivado")) }
                @if let Some(words) = priority_words(card.priority) {
                    (priority(words, card.priority >= Priority::High))
                }
                @for label in &card.labels { (tag(label)) }
            }
            @if let Some(assignee) = &card.assignee {
                div.row {
                    span.muted { "Responsável" } (avatar(person(assignee))) span { (assignee.name) }
                }
            }
            @if let Some(claim) = &card.claim {
                div.row.claim {
                    (avatar(Who::Agent(&claim.agent.name)))
                    span {
                        strong { (claim.agent.name) } " está trabalhando neste card, começou "
                        (relative_time(claim.claimed_at)) ". O claim expira se ficar "
                        (duration(claim.lease_seconds)) " sem sinal."
                    }
                }
            } @else if let Some(claim) = &card.expired_claim {
                p.claim {
                    "O claim de " strong { (claim.agent.name) } " expirou "
                    (relative_time(claim.expires_at)) ". O card está livre para outro agente."
                }
            }
            @if card.description.trim().is_empty() {
                p.muted { "Sem descrição." }
            } @else {
                (description)
            }
        }
        (links("Bloqueado por", &card.blocked_by))
        (links("Bloqueia", &card.blocks))
        @if !card.pages.is_empty() {
            section.card-section {
                h2 { "Páginas" }
                ul.links {
                    @for page in &card.pages {
                        (page_link(&page.title, &wiki::page_url(cx.slug(), &page.slug), page.archived))
                    }
                }
            }
        }
        section.card-section aria-label="Comentários" {
            h2 { "Comentários" span.count { (card.comments) } }
            @if let Some(cursor) = &comments.next_cursor {
                @let query = serde_urlencoded::to_string([("comments", cursor)]).unwrap_or_default();
                p { a href={ (card_path(cx.slug(), &card.key)) "?" (query) } { "Comentários anteriores" } }
            }
            @for (item, body) in comments.items.iter().zip(bodies).rev() {
                (comment(&item.id, person(&item.author), body.clone(), item.created_at, item.edited_at.is_some()))
            }
            @if comments.items.is_empty() { p.muted { "Nenhum comentário ainda." } }
        }
    }
}

/// `15 min`, `2 h`, `1 h 30 min`, kept on one line.
fn duration(seconds: i64) -> String {
    let minutes = (seconds + 59) / 60;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes}\u{a0}min"),
        (hours, 0) => format!("{hours}\u{a0}h"),
        (hours, minutes) => format!("{hours}\u{a0}h\u{a0}{minutes}\u{a0}min"),
    }
}

/// The latest events of the card. An expiry that is not in the log yet is shown all the same.
async fn history(app: &App, cx: &Cx, card: &Card) -> WebResult<Html> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let filter = Filter {
        subject_id: Some(card.id.clone()),
        ..Filter::default()
    };
    let list = app
        .call(move |app| events::list(app, &actor, &slug, &filter, &PageRequest::default()))
        .await?;
    let pending = card
        .expired_claim
        .as_ref()
        .filter(|claim| !claim.expiry_logged);
    // The page's own card needs no link to itself.
    let this = |preposition: &str| {
        let words = match preposition {
            "em " => "no card",
            "de " => "do card",
            "a " => "ao card",
            _ => "o card",
        };
        html! { (words) }
    };
    Ok(html! {
        (activity_list(html! {
            @if let Some(claim) = pending {
                (activity_item(0, Who::Agent(&claim.agent.name), expired(&this("")), claim.expires_at))
            }
            @for event in &list.items {
                @let what = describe_card(cx.slug(), event, &this);
                (activity_item(event.id, activity::who(event), what.unwrap_or_default(), event.created_at))
            }
        }))
        @if list.next_cursor.is_some() {
            p { a href={ (cx.path("activity")) "?subject_id=" (card.id) } { "Histórico completo" } }
        }
    })
}

#[derive(Deserialize)]
struct NewComment {
    body: String,
}

async fn post_comment(
    State(app): State<App>,
    cx: Cx,
    Path((_, reference)): Path<(String, String)>,
    CsrfForm(NewComment { body }): CsrfForm<NewComment>,
) -> WebResult<Redirect> {
    let path = card_path(cx.slug(), &reference);
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    // Browsers send a form's line breaks as CRLF.
    let body = body.replace("\r\n", "\n");
    let created = app
        .call(move |app| comments::create(app, &actor, &slug, &reference, body))
        .await?;
    Ok(Redirect::to(&format!("{path}#comment-{}", created.id)))
}

// ---- Events and search ----

/// This module's events in the activity feed, continuing "<name> …". None if not its own.
pub fn describe(ws: &str, event: &Event) -> Option<Html> {
    let text = |key: &str| event.payload[key].as_str().unwrap_or("?");
    let name = html! { em { (text("name")) } };
    let on_board = html! { " do board " em { (text("board")) } };
    Some(match (event.subject.kind.as_str(), event.verb.as_str()) {
        ("card", _) => {
            let link = |preposition: &str| {
                html! {
                    (preposition)
                    a href=(card_path(ws, text("key"))) { (text("key")) " " (text("title")) }
                }
            };
            return describe_card(ws, event, &link);
        }
        ("board", "created") => html! { "criou o board " (name) },
        ("board", "renamed") => {
            html! { "renomeou o board de " em { (text("from")) } " para " (name) }
        }
        ("column", "created") => html! { "criou a coluna " (name) (on_board) },
        ("column", "renamed") => {
            html! { "renomeou a coluna de " em { (text("from")) } " para " (name) (on_board) }
        }
        ("column", "reordered") => html! { "mudou a ordem da coluna " (name) (on_board) },
        ("column", "deleted") => html! { "excluiu a coluna " (name) (on_board) },
        ("workspace", "card_prefix_changed") => {
            html! { "mudou o prefixo dos cards de " em { (text("from")) } " para " em { (text("prefix")) } }
        }
        _ => return None,
    })
}

fn expired(card: &Html) -> Html {
    html! { "ficou sem sinal e perdeu " (card) ": o claim expirou" }
}

/// A card's event. `card` names the card after a preposition with its space: `em `, `de `, `a `
/// or none.
fn describe_card(ws: &str, event: &Event, card: &dyn Fn(&str) -> Html) -> Option<Html> {
    let payload = &event.payload;
    let text = |key: &str| payload[key].as_str().unwrap_or("?");
    let from_to = html! { " de " em { (text("from")) } " para " em { (text("to")) } };
    Some(match event.verb.as_str() {
        "created" => html! { "criou " (card("")) " em " em { (text("column")) } },
        "updated" => html! { "mudou " (changes(payload)) " " (card("de ")) },
        "moved" => html! { "moveu " (card("")) (from_to) },
        "reordered" => html! { "mudou a ordem " (card("de ")) " em " em { (text("column")) } },
        "archived" => html! { "arquivou " (card("")) },
        "restored" => html! { "tirou " (card("")) " do arquivo" },
        "claimed" => html! {
            "começou a trabalhar " (card("em "))
            @if payload["to"].is_string() { ", movido" (from_to) }
        },
        "released" => html! {
            "liberou " (card(""))
            @if event.actor.id.as_deref() != payload["agent_id"].as_str() {
                ", que estava com " em { (text("agent")) }
            }
        },
        "completed" => html! { "concluiu " (card("")) ", movido" (from_to) },
        "claim_expired" => {
            let at = text("expired_at").parse::<jiff::Timestamp>().ok();
            let at = at.map(|at| Timestamp(at.as_millisecond()));
            // The event may have been written long after, by the next change to the board.
            let late = at.filter(|at| event.created_at.0 - at.0 > 60_000);
            html! { (expired(&card(""))) @if let Some(at) = late { " " (relative_time(at)) } }
        }
        "commented" => html! { "comentou " (card("em ")) },
        "comment_edited" => html! { "editou um comentário " (card("em ")) },
        "blocked" | "unblocked" => {
            let blocker = &payload["blocker"];
            let part = |key: &str| blocker[key].as_str().unwrap_or("?");
            html! {
                @if event.verb == "blocked" { "marcou " (card("")) " como bloqueado por " }
                @else { "removeu o bloqueio " (card("de ")) " por " }
                a href=(card_path(ws, part("key"))) { (part("key")) " " (part("title")) }
            }
        }
        "page_linked" | "page_unlinked" => {
            let part = |key: &str| payload["page"][key].as_str().unwrap_or("?");
            let page = html! { a href=(wiki::page_url(ws, part("id"))) { (part("title")) } };
            html! {
                @if event.verb == "page_linked" { "vinculou a página " (page) " " (card("a ")) }
                @else { "desvinculou a página " (page) " " (card("de ")) }
            }
        }
        _ => return None,
    })
}

/// `o título e a prioridade de média para alta`.
fn changes(payload: &serde_json::Value) -> Html {
    let changes = &payload["changes"];
    let end = |field: &str, key: &str| changes[field][key].as_str().unwrap_or("ninguém").to_owned();
    let words = |key: &str| {
        serde_json::from_value(changes["priority"][key].clone())
            .ok()
            .and_then(priority_words)
            .unwrap_or("nenhuma")
    };
    let mut parts = Vec::new();
    for (field, name) in [
        ("title", "o título"),
        ("description", "a descrição"),
        ("labels", "as etiquetas"),
    ] {
        if !changes[field].is_null() {
            parts.push(html! { (name) });
        }
    }
    if !changes["priority"].is_null() {
        parts.push(html! { "a prioridade (" (words("from")) " → " (words("to")) ")" });
    }
    if !changes["assignee"].is_null() {
        let (from, to) = (end("assignee", "from"), end("assignee", "to"));
        parts.push(html! { "o responsável (" (from) " → " (to) ")" });
    }
    let last = parts.len().saturating_sub(1);
    html! {
        @for (n, part) in parts.iter().enumerate() {
            @if n > 0 { @if n == last { " e " } @else { ", " } }
            (part)
        }
    }
}

/// What this module's search results are called, and where they open. None if not its own.
pub fn link(ws: &str, kind: &str, id: &str) -> Option<(&'static str, String)> {
    (kind == "card").then(|| ("card", card_path(ws, id)))
}
