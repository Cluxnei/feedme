//! The board and the card pages. Reading, and commenting.

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::comments::{Back, Posted, why_refused};
use super::files;
use super::{Cx, WebResult, activity, board_settings, wiki};
use crate::page::{Page, PageRequest};
use crate::service::board::boards::{self, Board};
use crate::service::board::cards::{self, Card, Link};
use crate::service::board::claims::Claim;
use crate::service::board::comments::{self, Comment};
use crate::service::board::mentions::{self, Mention};
use crate::service::board::{Kind, Person, Priority};
use crate::service::events::{self, Event, Filter};
use crate::service::{Role, connect};
use crate::time::Timestamp;
use crate::ui::activity::{activity_item, activity_list};
use crate::ui::board::{self as view, priority};
use crate::ui::comment::{CommentForm, comment, comment_form};
use crate::ui::connect::first_cards;
use crate::ui::shell::{Nav, page_header, page_header_with};
use crate::ui::{
    Author, CardLink, Status, Who, card_link, live_region, page_link, relative_time, status, tag,
};
use crate::{App, Error, Language, Result};

/// Cards shown in a column. More than that and nobody reads them; the count tells the rest.
const COLUMN_LIMIT: usize = 100;

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/board", get(show))
        .route("/w/{ws}/board/columns", get(columns))
        .route(
            "/w/{ws}/cards/{card}",
            // The form counts for itself what it takes.
            get(show_card)
                .post(post_comment)
                .layer(DefaultBodyLimit::disable()),
        )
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
    let list = app.call(move |app| boards::list(app, &actor, &slug, false, &all));
    let list = list.await?.items;
    let (board, columns) = load_board(&app, &cx, which.board).await?;
    let url = |path: &str, board: &Board| format!("{}?board={}", cx.path(path), board.id);
    let content = html! {
        (page_header_with(cx.lang, &board.name, true, html! {
            @if boards::may_manage(&cx.access) {
                a.action href=(board_settings::path(&cx, &board.id)) { (cx.lang.pick("Settings", "Configurar")) }
            }
        }))
        @if list.len() > 1 {
            nav.tabs aria-label=(cx.lang.pick("Boards", "Boards")) {
                @for other in &list {
                    a href=(url("board", other))
                      aria-current=[(other.id == board.id).then_some("page")] { (other.name) }
                }
            }
        }
        (live_region(&url("board/columns", &board), &["card", "column", "board", "agent"], columns))
    };
    Ok(cx.page(&board.name, Nav::Board, content))
}

async fn columns(State(app): State<App>, cx: Cx, Query(which): Query<Which>) -> WebResult<Html> {
    Ok(load_board(&app, &cx, which.board).await?.1)
}

async fn load_board(app: &App, cx: &Cx, board: Option<String>) -> WebResult<(Board, Html)> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let (board, cards, connected) = app
        .call(move |app| {
            let (board, cards) =
                cards::overview(app, &actor, &slug, board.as_deref(), COLUMN_LIMIT)?;
            // Only asked in a workspace that is still empty.
            let connected = match cards::exist(app, &actor, &slug)? {
                true => None,
                false => Some(connect::any_connected(app, &actor, &slug)?),
            };
            Ok((board, cards, connected))
        })
        .await?;
    let lang = cx.lang;
    let columns = view::board(
        lang,
        html! {
            @for (column, cards) in board.columns.iter().zip(&cards) {
                (view::column(&column.id, &column.name, column.cards as usize, html! {
                    @for card in cards { (board_card(lang, cx.slug(), card)) }
                    @if column.cards as usize > cards.len() {
                        @let more = column.cards as usize - cards.len();
                        p.muted { (lang.pick(html! { "and " (more) " more" }, html! { "e mais " (more) })) }
                    } @else if cards.is_empty() && connected.is_none() {
                        p.muted.none { (lang.pick("No cards", "Nenhum card")) }
                    }
                }))
            }
        },
    );
    let content = html! {
        // Here, for the pages that are open as it is archived.
        @if board.archived_at.is_some() {
            p.notice {
                (lang.pick(
                    "This board is archived. Its cards stay here to be read, and agents are not handed any of them.",
                    "Este board está arquivado. Os cards continuam aqui para leitura, e nenhum é entregue a agentes.",
                ))
            }
        }
        @if let Some(connected) = connected {
            (first_cards(lang, connected, &cx.path("connect")))
        }
        (columns)
    };
    Ok((board, content))
}

/// `claim` is the active one of the card at hand, if any: all that is known of who is at work.
fn person<'a>(ws: &str, person: &'a Person, claim: Option<&Claim>) -> Author<'a> {
    let works = claim.is_some_and(|claim| claim.agent.id == person.id);
    Author {
        who: match person.kind.as_str() {
            "agent" if works => Who::Working(&person.name),
            "agent" => Who::Agent(&person.name),
            _ => Who::Human(&person.name),
        },
        href: Some(activity::path_of(ws, &person.id)),
    }
}

/// Whose claim it is, or was.
fn holder<'a>(ws: &str, claim: &'a Claim, active: bool) -> Author<'a> {
    let name = &claim.agent.name;
    Author {
        who: if active {
            Who::Working(name)
        } else {
            Who::Agent(name)
        },
        href: Some(activity::path_of(ws, &claim.agent.id)),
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

fn priority_words(lang: Language, value: Priority) -> Option<&'static str> {
    match value {
        Priority::None => None,
        Priority::Low => Some(lang.pick("low", "baixa")),
        Priority::Medium => Some(lang.pick("medium", "média")),
        Priority::High => Some(lang.pick("high", "alta")),
        Priority::Urgent => Some(lang.pick("urgent", "urgente")),
    }
}

/// The card's board, at the card's column.
fn column_path(ws: &str, card: &Card) -> String {
    let (board, column) = (&card.board.id, &card.column.id);
    format!("/w/{ws}/board?board={board}#column-{column}")
}

pub(super) fn card_path(ws: &str, reference: &str) -> String {
    format!("/w/{ws}/cards/{reference}")
}

/// Cards that others, or a page, are linked to.
pub(super) fn card_links(lang: Language, ws: &str, links: &[Link]) -> Html {
    html! {
        ul.links {
            @for link in links { (linked_card(lang, ws, link)) }
        }
    }
}

fn linked_card(lang: Language, ws: &str, link: &Link) -> Html {
    let card = CardLink {
        key: &link.key,
        title: &link.title,
        href: &card_path(ws, &link.key),
        done: link.done,
        archived: link.archived,
    };
    card_link(lang, &card)
}

fn board_card(lang: Language, ws: &str, card: &Card) -> Html {
    let labels: Vec<&str> = card.labels.iter().map(String::as_str).collect();
    // Someone else may have finished the card since: then who went silent on it is no news.
    let silent = card
        .expired_claim
        .as_ref()
        .filter(|_| card.column.kind != Kind::Done);
    let claim = card.claim.as_ref().or(silent);
    view::card(
        lang,
        &view::Card {
            id: &card.id,
            key: &card.key,
            title: &card.title,
            href: &card_path(ws, &card.key),
            labels: &labels,
            priority: priority_words(lang, card.priority)
                .filter(|_| card.priority >= Priority::High),
            status: state(card),
            silent: silent.is_some(),
            by: claim
                .map(|claim| holder(ws, claim, silent.is_none()))
                .or_else(|| {
                    card.assignee
                        .as_ref()
                        .map(|assignee| person(ws, assignee, None))
                }),
            comments: card.comments as usize,
            at: match state(card) {
                Status::Working => claim.map_or(card.updated_at, Claim::last_sign),
                _ => card.updated_at,
            },
        },
    )
}

// ---- A card ----

/// How many comments a card shows at a time.
const COMMENTS: usize = 50;

/// How many of the cards and pages that mention it a card shows.
const MENTIONS: usize = 20;

/// The address of a comment, on whichever page of its card's comments has it now.
pub(super) async fn comment_path(
    app: &App,
    cx: &Cx,
    card: &str,
    comment: &str,
) -> WebResult<String> {
    let cursor = {
        let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
        let (card, comment) = (card.to_owned(), comment.to_owned());
        app.call(move |app| comments::cursor_to(app, &actor, &slug, &card, &comment, COMMENTS))
            .await?
    };
    let path = match &cursor {
        Some(cursor) => older_path(cx.slug(), card, cursor),
        None => card_path(cx.slug(), card),
    };
    Ok(format!("{path}#comment-{comment}"))
}

/// A card with the page of comments at this cursor.
fn older_path(ws: &str, card: &str, cursor: &str) -> String {
    let query = serde_urlencoded::to_string([("comments", cursor)]).unwrap_or_default();
    format!("{}?{query}", card_path(ws, card))
}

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
    card_page(&app, &cx, &reference, older.comments, None).await
}

/// `back` is a comment to put back in its box: see `web::comments`.
pub(super) async fn card_page(
    app: &App,
    cx: &Cx,
    reference: &str,
    older: Option<String>,
    back: Option<Back<'_>>,
) -> WebResult<Html> {
    let lang = cx.lang;
    let latest = older.is_none();
    let loaded = load_card(app, cx, reference, older).await?;
    let card = &loaded.card;
    let path = cx.path(&format!("cards/{}", card.key));
    let content = content(cx, &loaded);
    let content = html! {
        (page_header(lang, &card.key, latest))
        @if latest {
            (live_region(&format!("{path}/content"), &["card", "column", "board", "page"], content))
        } @else {
            (content)
            p { a href=(path) { (lang.pick("Back to the latest comments", "Voltar aos comentários mais recentes")) } }
        }
        @if cx.access.role >= Role::Member {
            (new_comment(app, cx, &path, back))
        } @else {
            p.muted.card-section {
                (lang.pick(
                    "Viewers follow along. Commenting is for members of the workspace.",
                    "Leitores acompanham; comentar é para membros do workspace.",
                ))
            }
        }
        @let title = lang.pick("History", "Histórico");
        section.card-section aria-label=(title) {
            h2 { (title) }
            (live_region(&format!("{path}/history"), &["card"], history(app, cx, card).await?))
        }
        p.report { a href={ (cx.path("report")) "?card=" (card.key) } { (lang.pick("Report abuse", "Denunciar abuso")) } }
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
    mentions: Page<Mention>,
}

async fn load_card(
    app: &App,
    cx: &Cx,
    reference: &str,
    older: Option<String>,
) -> WebResult<Loaded> {
    let lang = cx.lang;
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let reference = reference.to_owned();
    let page = PageRequest {
        limit: Some(COMMENTS),
        cursor: older,
    };
    let loaded = app.call(move |app| {
        let card = cards::get(app, &actor, &slug, &reference)?;
        let comments = comments::list(app, &actor, &slug, &card.id, &page)?;
        let some = PageRequest {
            limit: Some(MENTIONS),
            cursor: None,
        };
        // One by one: an unclosed code block in one must not swallow the links of the next.
        let render = |text: &str| wiki::render_body(lang, app, &actor, &slug, text);
        Ok(Loaded {
            description: render(&card.description)?,
            bodies: comments
                .items
                .iter()
                .map(|item| render(&item.body))
                .collect::<Result<_>>()?,
            mentions: mentions::of_card(app, &actor, &slug, &card.id, &some)?,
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
        mentions,
    } = loaded;
    let lang = cx.lang;
    let links = |title: &str, links: &[Link]| {
        html! {
            @if !links.is_empty() {
                section.card-section {
                    h2 { (title) }
                    (card_links(lang, cx.slug(), links))
                }
            }
        }
    };
    html! {
        article class={ "card-page" @if card.claim.is_some() { " working" } } {
            h2.card-heading { (card.title) }
            div.row {
                (status(lang, state(card)))
                a.muted href=(column_path(cx.slug(), card)) { (card.board.name) " › " (card.column.name) }
                @if card.archived_at.is_some() { (tag(lang.pick("archived", "arquivado"))) }
                @if card.board_archived { (tag(lang.pick("archived board", "board arquivado"))) }
                @if let Some(words) = priority_words(lang, card.priority) {
                    (priority(lang, words, card.priority >= Priority::High))
                }
                @for label in &card.labels { (tag(label)) }
            }
            @if let Some(assignee) = &card.assignee {
                @let by = person(cx.slug(), assignee, card.claim.as_ref());
                div.row #assignee {
                    span.muted { (lang.pick("Assignee", "Responsável")) } (by.avatar(lang)) span { (by.name()) }
                }
            }
            @if let Some(claim) = &card.claim {
                div.row.claim #claim {
                    @let by = holder(cx.slug(), claim, true);
                    (by.avatar(lang))
                    @let agent = html! { strong { (by.name()) } };
                    @let sign = relative_time(lang, claim.last_sign());
                    @let since = relative_time(lang, claim.claimed_at);
                    @let lease = duration(claim.lease_seconds);
                    span {
                        (lang.pick(
                            html! {
                                "Claimed by " (agent) ", " (since) ". Last sign of life " (sign)
                                ". The claim expires after " (lease) " without one."
                            },
                            html! {
                                (agent) " está trabalhando neste card, começou " (since)
                                ". Último sinal de vida " (sign)
                                ". O claim expira se ficar " (lease) " sem sinal."
                            },
                        ))
                    }
                }
            } @else if let Some(claim) = &card.expired_claim {
                @let agent = html! { strong { (holder(cx.slug(), claim, false).name()) } };
                @let when = relative_time(lang, claim.expires_at);
                p.claim #claim {
                    (lang.pick(
                        html! { "The claim of " (agent) " expired " (when) ". The card is free for another agent." },
                        html! { "O claim de " (agent) " expirou " (when) ". O card está livre para outro agente." },
                    ))
                }
            }
            @if card.description.trim().is_empty() {
                p.muted { (lang.pick("No description.", "Sem descrição.")) }
            } @else {
                (description)
            }
        }
        @if !card.attachments.is_empty() {
            @let title = lang.pick("Files", "Arquivos");
            section.card-section aria-label=(title) {
                h2 { (title) span.count { (card.attachments.len()) } }
                (files::render(lang, cx.slug(), &card.attachments))
            }
        }
        (links(lang.pick("Blocked by", "Bloqueado por"), &card.blocked_by))
        (links(lang.pick("Blocks", "Bloqueia"), &card.blocks))
        @if !card.pages.is_empty() {
            section.card-section {
                h2 { (lang.pick("Pages", "Páginas")) }
                ul.links {
                    @for page in &card.pages {
                        (page_link(lang, &page.title, &wiki::page_url(cx.slug(), &page.slug), page.archived))
                    }
                }
            }
        }
        (mentioned_in(cx, card, mentions))
        @let title = lang.pick("Comments", "Comentários");
        section.card-section aria-label=(title) {
            h2 { (title) span.count { (card.comments) } }
            @if let Some(cursor) = &comments.next_cursor {
                p { a href=(older_path(cx.slug(), &card.key, cursor)) { (lang.pick("Earlier comments", "Comentários anteriores")) } }
            }
            @for (item, body) in comments.items.iter().zip(bodies).rev() {
                @let own = item.author.kind == "user" && item.author.id == cx.session.user.id;
                @let edit = (own && cx.access.role >= Role::Member)
                    .then(|| super::comments::edit_path(cx.slug(), &card.key, &item.id));
                (comment(lang, &item.id, &person(cx.slug(), &item.author, card.claim.as_ref()), body.clone(), item.created_at, item.edited_at.is_some(), edit.as_deref()))
            }
            @if comments.items.is_empty() { p.muted { (lang.pick("No comments yet.", "Nenhum comentário ainda.")) } }
        }
    }
}

/// What cites the card in a text, which is not to be taken for what somebody linked to it.
fn mentioned_in(cx: &Cx, card: &Card, mentions: &Page<Mention>) -> Html {
    let lang = cx.lang;
    html! {
        @if !mentions.items.is_empty() {
            section.card-section {
                h2 { (lang.pick("Mentioned in", "Mencionado em")) }
                ul.links {
                    @for mention in &mentions.items {
                        @match mention {
                            Mention::Card { card, .. } => (linked_card(lang, cx.slug(), card)),
                            Mention::Page(page) => (page_link(lang, &page.title, &wiki::page_url(cx.slug(), &page.slug), page.archived)),
                        }
                    }
                }
                @if mentions.next_cursor.is_some() {
                    p { a href={ (cx.path("search")) "?q=" (card.key) } { (lang.pick("Search for all of them", "Buscar todos")) } }
                }
            }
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
    let lang = cx.lang;
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let filter = Filter {
        subject_id: Some(card.id.clone()),
        ..Filter::default()
    };
    let list = app
        .call(move |app| events::list_joined(app, &actor, &slug, &filter, &PageRequest::default()))
        .await?;
    let pending = card
        .expired_claim
        .as_ref()
        .filter(|claim| !claim.expiry_logged);
    // The page's own card needs no link to itself.
    let this = Named::this();
    Ok(html! {
        (activity_list(html! {
            @if let Some(claim) = pending {
                (activity_item(lang, 0, &holder(cx.slug(), claim, false), expired(lang, &this), None, claim.expires_at))
            }
            @for event in &list.items {
                @let what = describe_card(lang, cx.slug(), event, &this);
                (activity_item(lang, event.id, &activity::by(cx.slug(), event), what.unwrap_or_default(), activity::files_joined(event).as_deref(), event.created_at))
            }
        }))
        @if list.next_cursor.is_some() {
            p { a href={ (cx.path("activity")) "?subject_id=" (card.id) } { (lang.pick("Full history", "Histórico completo")) } }
        }
    })
}

async fn post_comment(
    State(app): State<App>,
    Path((_, reference)): Path<(String, String)>,
    Posted {
        cx,
        body,
        images,
        room: _room,
        expired,
        lost_images,
    }: Posted,
) -> WebResult<Response> {
    if expired {
        let back = Back::Unsent {
            text: &body,
            lost_images,
        };
        let page = card_page(&app, &cx, &reference, None, Some(back)).await?;
        return Ok(page.into_response());
    }
    let path = card_path(cx.slug(), &reference);
    let had_images = !images.is_empty();
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let created = {
        let (card, body) = (reference.clone(), body.clone());
        app.call(move |app| comments::create_with_images(app, &actor, &slug, &card, body, &images))
            .await
    };
    let error = match created {
        Ok(created) => {
            let to = format!("{path}#comment-{}", created.id);
            return Ok(Redirect::to(&to).into_response());
        }
        Err(error) => error,
    };
    // Back to the form, with what was written still in it.
    let Some(why) = why_refused(cx.lang, &error, &body, true) else {
        return Err(error.into());
    };
    // One about the images says so itself.
    let about_text = matches!(&error, Error::Invalid { field: "body", .. });
    let back = Back::Refused {
        text: &body,
        why,
        lost_images: had_images && about_text,
    };
    let page = card_page(&app, &cx, &reference, None, Some(back)).await?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

// ---- The comment form ----

fn new_comment(app: &App, cx: &Cx, path: &str, back: Option<Back<'_>>) -> Html {
    let mut form = CommentForm {
        action: path,
        csrf: &cx.session.csrf,
        author: &cx.session.user.id,
        text: "",
        unsent: false,
        lost_images: false,
        refused: None,
        images: Some(app.config().max_file),
        edited_at: None,
        cancel: None,
    };
    Back::fill(back, &mut form);
    comment_form(cx.lang, &form)
}

// ---- Events and search ----

/// The card of an event, inside a sentence: a link, or only "the card" on its own page. Portuguese
/// joins the article to a preposition, so there it comes with one.
struct Named {
    /// After any English word.
    the: Html,
    o: Html,
    em: Html,
    de: Html,
    a: Html,
}

impl Named {
    fn link(ws: &str, event: &Event) -> Self {
        let text = |key: &str| event.payload[key].as_str().unwrap_or("?");
        let link =
            html! { a href=(card_path(ws, text("key"))) { (text("key")) " " (text("title")) } };
        Self {
            em: html! { "em " (link) },
            de: html! { "de " (link) },
            a: html! { "a " (link) },
            the: link.clone(),
            o: link,
        }
    }

    fn this() -> Self {
        Self {
            the: html! { "the card" },
            o: html! { "o card" },
            em: html! { "no card" },
            de: html! { "do card" },
            a: html! { "ao card" },
        }
    }
}

/// This module's events in the activity feed, continuing "<name> …". None if not its own.
pub fn describe(lang: Language, ws: &str, event: &Event) -> Option<Html> {
    let em = |key: &str| html! { em { (event.payload[key].as_str().unwrap_or("?")) } };
    let (name, from, board) = (em("name"), em("from"), em("board"));
    Some(match (event.subject.kind.as_str(), event.verb.as_str()) {
        ("card", _) => return describe_card(lang, ws, event, &Named::link(ws, event)),
        ("board", "created") => lang.pick(
            html! { "created the board " (name) },
            html! { "criou o board " (name) },
        ),
        ("board", "renamed") => lang.pick(
            html! { "renamed the board from " (from) " to " (name) },
            html! { "renomeou o board de " (from) " para " (name) },
        ),
        ("board", "archived") => lang.pick(
            html! { "archived the board " (name) },
            html! { "arquivou o board " (name) },
        ),
        ("board", "restored") => lang.pick(
            html! { "restored the board " (name) " from the archive" },
            html! { "tirou o board " (name) " do arquivo" },
        ),
        ("column", "created") => lang.pick(
            html! { "created the column " (name) " on the board " (board) },
            html! { "criou a coluna " (name) " do board " (board) },
        ),
        ("column", "renamed") => lang.pick(
            html! { "renamed the column from " (from) " to " (name) " on the board " (board) },
            html! { "renomeou a coluna de " (from) " para " (name) " do board " (board) },
        ),
        ("column", "reordered") => lang.pick(
            html! { "reordered the column " (name) " on the board " (board) },
            html! { "mudou a ordem da coluna " (name) " do board " (board) },
        ),
        ("column", "deleted") => lang.pick(
            html! { "deleted the column " (name) " from the board " (board) },
            html! { "excluiu a coluna " (name) " do board " (board) },
        ),
        ("workspace", "card_prefix_changed") => lang.pick(
            html! { "changed the prefix of the cards from " (from) " to " (em("prefix")) },
            html! { "mudou o prefixo dos cards de " (from) " para " (em("prefix")) },
        ),
        _ => return None,
    })
}

fn expired(lang: Language, card: &Named) -> Html {
    lang.pick(
        html! { "went silent and lost " (card.the) ": the claim expired" },
        html! { "ficou sem sinal e perdeu " (card.o) ": o claim expirou" },
    )
}

/// A card's event, continuing "<name> …".
fn describe_card(lang: Language, ws: &str, event: &Event, card: &Named) -> Option<Html> {
    let payload = &event.payload;
    let text = |key: &str| payload[key].as_str().unwrap_or("?");
    let em = |key: &str| html! { em { (text(key)) } };
    let (from, to, column) = (em("from"), em("to"), em("column"));
    let agent = activity::named(ws, text("agent"), payload["agent_id"].as_str());
    Some(match event.verb.as_str() {
        "created" => lang.pick(
            html! { "created " (card.the) " in " (column) },
            html! { "criou " (card.o) " em " (column) },
        ),
        "updated" => lang.pick(
            html! { "changed " (changes(lang, payload)) " of " (card.the) },
            html! { "mudou " (changes(lang, payload)) " " (card.de) },
        ),
        "moved" => lang.pick(
            html! { "moved " (card.the) " from " (from) " to " (to) },
            html! { "moveu " (card.o) " de " (from) " para " (to) },
        ),
        "reordered" => lang.pick(
            html! { "reordered " (card.the) " in " (column) },
            html! { "mudou a ordem " (card.de) " em " (column) },
        ),
        "archived" => lang.pick(
            html! { "archived " (card.the) },
            html! { "arquivou " (card.o) },
        ),
        "restored" => lang.pick(
            html! { "restored " (card.the) " from the archive" },
            html! { "tirou " (card.o) " do arquivo" },
        ),
        "claimed" if payload["to"].is_string() => lang.pick(
            html! { "claimed " (card.the) " and moved it from " (from) " to " (to) },
            html! { "começou a trabalhar " (card.em) ", movido de " (from) " para " (to) },
        ),
        "claimed" => lang.pick(
            html! { "claimed " (card.the) },
            html! { "começou a trabalhar " (card.em) },
        ),
        "released" if payload["to"].is_string() => {
            let others = event.actor.id.as_deref() != payload["agent_id"].as_str();
            lang.pick(
                html! {
                    "released " (card.the) @if others { ", which was claimed by " (agent) }
                    " and moved it back from " (from) " to " (to)
                },
                html! {
                    "liberou " (card.o) @if others { ", que estava com " (agent) }
                    ", de volta de " (from) " para " (to)
                },
            )
        }
        "released" if event.actor.id.as_deref() != payload["agent_id"].as_str() => lang.pick(
            html! { "released " (card.the) ", which was claimed by " (agent) },
            html! { "liberou " (card.o) ", que estava com " (agent) },
        ),
        "released" => lang.pick(
            html! { "released " (card.the) },
            html! { "liberou " (card.o) },
        ),
        "completed" => lang.pick(
            html! { "completed " (card.the) " and moved it from " (from) " to " (to) },
            html! { "concluiu " (card.o) ", movido de " (from) " para " (to) },
        ),
        "claim_expired" => {
            let at = text("expired_at").parse::<jiff::Timestamp>().ok();
            let at = at.map(|at| Timestamp(at.as_millisecond()));
            // The event may have been written long after, by the next change to the board.
            let late = at.filter(|at| event.created_at.0 - at.0 > 60_000);
            html! { (expired(lang, card)) @if let Some(at) = late { " " (relative_time(lang, at)) } }
        }
        "commented" => lang.pick(
            html! { "commented on " (card.the) },
            html! { "comentou " (card.em) },
        ),
        "comment_edited" => lang.pick(
            html! { "edited a comment on " (card.the) },
            html! { "editou um comentário " (card.em) },
        ),
        "blocked" | "unblocked" => {
            let part = |key: &str| payload["blocker"][key].as_str().unwrap_or("?");
            let blocker =
                html! { a href=(card_path(ws, part("key"))) { (part("key")) " " (part("title")) } };
            if event.verb == "blocked" {
                lang.pick(
                    html! { "marked " (card.the) " as blocked by " (blocker) },
                    html! { "marcou " (card.o) " como bloqueado por " (blocker) },
                )
            } else {
                lang.pick(
                    html! { "marked " (card.the) " as no longer blocked by " (blocker) },
                    html! { "removeu o bloqueio " (card.de) " por " (blocker) },
                )
            }
        }
        "page_linked" | "page_unlinked" => {
            let part = |key: &str| payload["page"][key].as_str().unwrap_or("?");
            let page = html! { a href=(wiki::page_url(ws, part("id"))) { (part("title")) } };
            if event.verb == "page_linked" {
                lang.pick(
                    html! { "linked the page " (page) " to " (card.the) },
                    html! { "vinculou a página " (page) " " (card.a) },
                )
            } else {
                lang.pick(
                    html! { "unlinked the page " (page) " from " (card.the) },
                    html! { "desvinculou a página " (page) " " (card.de) },
                )
            }
        }
        "file_attached" if let Some(count) = activity::file_count(event) => lang.pick(
            html! { "attached " (count) " files to " (card.the) },
            html! { "anexou " (count) " arquivos " (card.a) },
        ),
        "mentioned" => {
            let part = |key: &str| payload["in"][key].as_str().unwrap_or("?");
            let place = match part("kind") {
                "page" => html! { a href=(wiki::page_url(ws, part("id"))) { (part("title")) } },
                _ => {
                    html! { a href=(card_path(ws, part("key"))) { (part("key")) " " (part("title")) } }
                }
            };
            lang.pick(
                html! { "mentioned " (card.the) " in " (place) },
                html! { "mencionou " (card.o) " em " (place) },
            )
        }
        "file_attached" => lang.pick(
            html! { "attached " (em("file")) " to " (card.the) },
            html! { "anexou " (em("file")) " " (card.a) },
        ),
        "file_removed" => lang.pick(
            html! { "removed the file " (em("file")) " from " (card.the) },
            html! { "removeu o arquivo " (em("file")) " " (card.de) },
        ),
        _ => return None,
    })
}

/// `the title and the priority (medium → high)`.
fn changes(lang: Language, payload: &serde_json::Value) -> Html {
    let changes = &payload["changes"];
    let assignee = |key: &str| {
        let name = changes["assignee"][key].as_str();
        name.unwrap_or(lang.pick("no one", "ninguém"))
    };
    let priority = |key: &str| {
        serde_json::from_value(changes["priority"][key].clone())
            .ok()
            .and_then(|value| priority_words(lang, value))
            .unwrap_or(lang.pick("none", "nenhuma"))
    };
    let mut parts = Vec::new();
    for (field, name) in [
        ("title", lang.pick("the title", "o título")),
        ("description", lang.pick("the description", "a descrição")),
        ("labels", lang.pick("the labels", "as etiquetas")),
    ] {
        if !changes[field].is_null() {
            parts.push(name.to_owned());
        }
    }
    if !changes["priority"].is_null() {
        let name = lang.pick("the priority", "a prioridade");
        parts.push(format!(
            "{name} ({} → {})",
            priority("from"),
            priority("to")
        ));
    }
    if !changes["assignee"].is_null() {
        let name = lang.pick("the assignee", "o responsável");
        parts.push(format!(
            "{name} ({} → {})",
            assignee("from"),
            assignee("to")
        ));
    }
    let last = parts.len().saturating_sub(1);
    html! {
        @for (n, part) in parts.iter().enumerate() {
            @if n > 0 { @if n == last { (lang.pick(" and ", " e ")) } @else { ", " } }
            (part)
        }
    }
}

/// What this module's search results are called, and where they open. None if not its own.
pub fn link(lang: Language, ws: &str, kind: &str, id: &str) -> Option<(&'static str, String)> {
    (kind == "card").then(|| (lang.pick("card", "card"), card_path(ws, id)))
}
