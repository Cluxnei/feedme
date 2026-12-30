//! The board and the card pages. Reading, and commenting.

use std::collections::HashMap;

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::comments::{Back, NotTaken, Posted, posted, why_refused};
use super::files;
use super::{Cx, WebResult, activity, board_settings, canvas, wiki};
use crate::page::{Page, PageRequest};
use crate::service::board::boards::{self, Board};
use crate::service::board::cards::{self, Card, Link};
use crate::service::board::claims::Claim;
use crate::service::board::comments::{self, Comment};
use crate::service::board::mentions::{self, Mention};
use crate::service::board::{Kind, Person, Priority};
use crate::service::events::{self, Event, Filter};
use crate::service::projects::{self, ProjectRef};
use crate::service::{Actor, Role, connect};
use crate::texts::{say, say_html};
use crate::time::Timestamp;
use crate::ui::activity::{activity_item, activity_list};
use crate::ui::board as view;
use crate::ui::brand::{self, symbol};
use crate::ui::comment::{CommentForm, comment, comment_form};
use crate::ui::connect::first_cards;
use crate::ui::form::Refused;
use crate::ui::shell::{Nav, following, page_header_with};
use crate::ui::{
    Author, CardLink, Status, Who, card_link, in_column, label, listed, live_region, page_link,
    relative_time, status, tag,
};
use crate::{App, Error, Language, Result};

/// Cards shown in a column. More than that and nobody reads them; the count tells the rest.
const COLUMN_LIMIT: usize = 100;

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/board", get(show))
        .route("/w/{ws}/board/columns", get(columns))
        .route("/w/{ws}/p/{project}/board", get(show))
        .route("/w/{ws}/p/{project}/board/columns", get(columns))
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

/// The board that an address asks for: in the project it names, or in the one that the board was moved to since. One
/// without a board gets the first one of that project, or of the first project in use.
async fn asked_board(app: &App, cx: &Cx, asked: Option<String>) -> WebResult<Board> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let within = match (cx.asked(), &asked) {
        // It may be of any project, if it is not said which.
        (None, Some(_)) => None,
        _ => Some(cx.asked_or_first().clone()),
    };
    let found = app.call(move |app| {
        let Some(asked) = asked else {
            let within = within.expect("there is one without a board");
            return first_board(app, &actor, &slug, &within);
        };
        let get = |project: Option<&str>, board: &str| {
            boards::get_in(app, &actor, &slug, project, Some(board))
        };
        match get(within.as_ref().map(|project| project.id.as_str()), &asked) {
            Err(Error::Project(projects::Refusal::Elsewhere { .. })) => get(None, &asked),
            // An address with a name is from when there was one project, and that board is the oldest.
            Err(Error::Project(projects::Refusal::WhichBoard(choices))) => {
                let oldest = choices.first().ok_or(Error::NotFound("board"))?;
                get(None, &oldest.id)
            }
            other => other,
        }
    });
    Ok(found.await?)
}

/// The boards of an archived project are archived with it, and can still be read.
fn first_board(app: &App, actor: &Actor, slug: &str, project: &ProjectRef) -> Result<Board> {
    if !project.archived {
        return boards::get_in(app, actor, slug, Some(&project.id), None);
    }
    let first = PageRequest {
        limit: Some(1),
        cursor: None,
    };
    let list = boards::list(app, actor, slug, all_of(project), &first)?;
    list.items
        .into_iter()
        .next()
        .ok_or(Error::NotFound("board"))
}

/// The boards that go together with one of this project.
fn all_of(project: &ProjectRef) -> boards::Which {
    boards::Which {
        project: Some(project.id.clone()),
        archived: project.archived,
    }
}

/// The address of a board, by its id.
pub(super) fn board_path(cx: &Cx, project: &ProjectRef, board: &str) -> String {
    format!("{}?board={board}", cx.place(project, "board"))
}

async fn show(State(app): State<App>, cx: Cx, Query(which): Query<Which>) -> WebResult<Response> {
    let asked = which.board.is_some();
    let board = asked_board(&app, &cx, which.board).await?;
    if !cx.is_at(&board.project) {
        // Not a permanent redirect: it may be moved, and another project may be the first.
        let to = match asked {
            true => board_path(&cx, &board.project, &board.id),
            false => cx.place(&board.project, "board"),
        };
        return Ok(Redirect::temporary(&to).into_response());
    }
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let all = PageRequest {
        limit: Some(100),
        cursor: None,
    };
    let which = all_of(&board.project);
    let list = app.call(move |app| boards::list(app, &actor, &slug, which, &all));
    let list = list.await?.items;
    let (board, columns) = load_board(&app, &cx, board).await?;
    let project = &board.project;
    let content = html! {
        (page_header_with(cx.lang, &board.name, true, html! {
            @if boards::may_manage(&cx.access) {
                a.action href=(board_settings::path(&cx, &board.id)) { (say!(cx.lang, board::settings)) }
            }
        }))
        @if list.len() > 1 {
            nav.tabs aria-label=(say!(cx.lang, board::boards)) {
                @for other in &list {
                    a href=(board_path(&cx, project, &other.id))
                      aria-current=[(other.id == board.id).then_some("page")] { (other.name) }
                }
            }
        }
        (cx.live_in(project, &format!("board/columns?board={}", board.id), &["card", "column", "board", "agent"], columns))
    };
    let page = cx.page_in(project, &board.name, Nav::Board, content);
    Ok(cx.answer_in(&app, project, page))
}

async fn columns(
    State(app): State<App>,
    cx: Cx,
    Query(which): Query<Which>,
) -> WebResult<Response> {
    let board = asked_board(&app, &cx, which.board).await?;
    if cx
        .asked()
        .is_some_and(|project| project.id != board.project.id)
    {
        // It was moved: the script loads the page again for a redirect, and the bar says where it is now.
        let to = board_path(&cx, &board.project, &board.id);
        return Ok(Redirect::temporary(&to).into_response());
    }
    // As it is asked by a page from before there were several projects, too: its board is still that one.
    Ok(load_board(&app, &cx, board).await?.1.into_response())
}

async fn load_board(app: &App, cx: &Cx, board: Board) -> WebResult<(Board, Html)> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let (board, cards, connected) = app
        .call(move |app| {
            let (board, cards) =
                cards::overview(app, &actor, &slug, Some(&board.id), COLUMN_LIMIT)?;
            let project = board.project.told();
            // Only asked in a workspace, or a project, that is still empty.
            let connected =
                match board.project.archived || cards::exist(app, &actor, &slug, project)? {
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
                (view::column(&column.id, &column.name, column.kind, column.cards as usize, html! {
                    @for card in cards { (board_card(lang, cx.slug(), card)) }
                    @if column.cards as usize > cards.len() {
                        @let more = column.cards as usize - cards.len();
                        p.muted { (say_html!(lang, board::and_more, count = more)) }
                    } @else if cards.is_empty() && connected.is_none() {
                        p.muted.none { (say!(lang, board::no_cards)) }
                    }
                }))
            }
        },
    );
    let content = html! {
        // Here, for the pages that are open as it is archived.
        @if board.project.archived {
            p.notice { (say!(lang, board::project_archived_cards_stay)) }
        } @else if board.archived_at.is_some() {
            p.notice {
                (say!(lang, board::this_board_archived_cards_stay))
            }
        }
        @if let Some(connected) = connected {
            (first_cards(lang, connected, &cx.path("connect"), board.project.told()))
        } @else if board.columns.iter().all(|column| column.cards == 0) {
            // Each column says that it has none.
            (symbol(brand::State::Hungry))
        }
        (columns)
    };
    Ok((board, content))
}

/// `claim` is the active one of the card at hand, if any: all that is known of who is at work.
pub(super) fn person<'a>(ws: &str, person: &'a Person, claim: Option<&Claim>) -> Author<'a> {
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
    } else if waits(card) {
        Status::Blocked
    } else {
        Status::Open
    }
}

/// Whether it waits for another card, also while somebody works on it.
fn waits(card: &Card) -> bool {
    card.column.kind != Kind::Done && card.pending_blockers().next().is_some()
}

fn priority_words(lang: Language, value: Priority) -> Option<&'static str> {
    match value {
        Priority::None => None,
        Priority::Low => Some(say!(lang, board::low)),
        Priority::Medium => Some(say!(lang, board::medium)),
        Priority::High => Some(say!(lang, board::high)),
        Priority::Urgent => Some(say!(lang, board::urgent)),
    }
}

/// The card's board, at the card's column.
fn column_path(cx: &Cx, card: &Card) -> String {
    let board = board_path(cx, &card.project, &card.board.id);
    format!("{board}#column-{}", card.column.id)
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
    let working = matches!(state(card), Status::Working);
    view::card(
        lang,
        &view::Card {
            id: &card.id,
            key: &card.key,
            title: &card.title,
            href: &card_path(ws, &card.key),
            labels: &labels,
            priority: card.priority,
            working,
            silent: silent.is_some(),
            blocked: waits(card),
            by: claim
                .map(|claim| holder(ws, claim, silent.is_none()))
                .or_else(|| {
                    card.assignee
                        .as_ref()
                        .map(|assignee| person(ws, assignee, None))
                }),
            comments: card.comments as usize,
            at: match &card.claim {
                Some(claim) if working => claim.last_sign(),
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
) -> WebResult<Response> {
    let (project, page) = card_page(&app, &cx, &reference, older.comments, None).await?;
    Ok(cx.answer_in(&app, &project, page))
}

/// With the project it is in. `back` is a comment to put back in its box: see `web::comments`.
pub(super) async fn card_page(
    app: &App,
    cx: &Cx,
    reference: &str,
    older: Option<String>,
    back: Option<Back<'_>>,
) -> WebResult<(ProjectRef, Html)> {
    let lang = cx.lang;
    let latest = older.is_none();
    let loaded = load_card(app, cx, reference, older).await?;
    let card = &loaded.card;
    let path = cx.path(&format!("cards/{}", card.key));
    let content = content(cx, &loaded, latest);
    let content = html! {
        div.card-page {
            @if latest {
                (cx.live(&format!("{path}/content"), &["card", "column", "board", "page", "frame"], content))
            } @else {
                (content)
                p.card-section { a href=(path) { (say!(lang, board::back_to_latest_comments)) } }
            }
            @if cx.access.role >= Role::Member {
                (new_comment(app, cx, &path, back))
            } @else {
                p.muted.card-section {
                    (say!(lang, board::viewers_follow_along_commenting_for))
                }
            }
            @let title = say!(lang, board::history);
            section.card-section aria-label=(title) {
                h2 { (title) }
                (live_region(&format!("{path}/history"), &["card"], history(app, cx, card).await?))
            }
            p.report { a href={ (cx.path("report")) "?card=" (card.key) } { (say!(lang, board::report_abuse)) } }
        }
    };
    let title = format!("{} {}", card.key, card.title);
    let page = cx.page_in(&card.project, &title, Nav::Board, content);
    Ok((card.project.clone(), page))
}

async fn card_content(
    State(app): State<App>,
    cx: Cx,
    Path((_, reference)): Path<(String, String)>,
) -> WebResult<Html> {
    let loaded = load_card(&app, &cx, &reference, None).await?;
    Ok(content(&cx, &loaded, true))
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
        let render = |ids: &str, text: &str| wiki::render_body(lang, app, &actor, &slug, ids, text);
        Ok(Loaded {
            description: render("", &card.description)?,
            bodies: comments
                .items
                .iter()
                .map(|item| render(&format!("comment-{}-", item.id), &item.body))
                .collect::<Result<_>>()?,
            mentions: mentions::of_card(app, &actor, &slug, &card.id, &some)?,
            card,
            comments,
        })
    });
    Ok(loaded.await?)
}

/// Everything about the card but its history. The stylesheet puts the facts and the links beside the rest where there
/// is room, and leaves them in this order where there is not. `live`, it follows events.
fn content(cx: &Cx, loaded: &Loaded, live: bool) -> Html {
    let Loaded {
        card,
        description,
        comments,
        bodies,
        mentions,
    } = loaded;
    let lang = cx.lang;
    let board = board_path(cx, &card.project, &card.board.id);
    html! {
        div.page-header {
            nav.crumbs aria-label=(say!(lang, board::path)) {
                ol {
                    li { a href=(board) { (card.board.name) } }
                    li { span.key aria-current="page" { (card.key) } }
                }
            }
            @if live { (following(lang)) }
        }
        h1.card-heading { (card.title) }
        (facts(cx, card))
        div.sheet.card-text {
            @if card.description.trim().is_empty() {
                p.muted { (say!(lang, board::no_description)) }
            } @else {
                (description)
            }
            @if !card.attachments.is_empty() {
                h2.of-files { (say!(lang, board::files)) " " span.count { (card.attachments.len()) } }
                (files::render(lang, cx.slug(), &card.attachments))
            }
        }
        (linked(cx, card, mentions))
        @let title = say!(lang, board::comments);
        section.card-section aria-label=(title) {
            h2 { (title) span.count { (card.comments) } }
            @if let Some(cursor) = &comments.next_cursor {
                p { a href=(older_path(cx.slug(), &card.key, cursor)) { (say!(lang, board::earlier_comments)) } }
            }
            @for (item, body) in comments.items.iter().zip(bodies).rev() {
                @let own = item.author.kind == "user" && item.author.id == cx.session.user.id;
                @let edit = (own && cx.access.role >= Role::Member)
                    .then(|| super::comments::edit_path(cx.slug(), &card.key, &item.id));
                (comment(lang, &item.id, &person(cx.slug(), &item.author, card.claim.as_ref()), body.clone(), item.created_at, item.edited_at.is_some(), edit.as_deref()))
            }
            @if comments.items.is_empty() { p.muted { (say!(lang, board::no_comments_yet)) } }
        }
    }
}

/// Where the card stands, who has it, and what is known of it at a glance.
fn facts(cx: &Cx, card: &Card) -> Html {
    let lang = cx.lang;
    let title = say!(lang, board::details);
    html! {
        section.sheet.card-facts aria-label=(title) {
            div.row {
                // By its id, it keeps the focus when the card moves, and its address with it.
                a #card-column class={ "column-link " (card.column.kind.as_str()) } href=(column_path(cx, card)) { (card.column.name) }
                @match state(card) {
                    _ if waits(card) => (view::blocked(lang)),
                    // The claim says more.
                    Status::Working => {}
                    state => (status(lang, state)),
                }
                @if card.archived_at.is_some() { (tag(say!(lang, board::tag_archived))) }
                @if card.board_archived { (tag(say!(lang, board::tag_archived_board))) }
            }
            @if let Some(claim) = &card.claim {
                div.claim.working #claim {
                    @let by = holder(cx.slug(), claim, true);
                    (by.avatar(lang))
                    @let agent = html! { strong { (by.name()) } };
                    @let sign = relative_time(lang, claim.last_sign());
                    @let since = relative_time(lang, claim.claimed_at);
                    @let lease = duration(lang, claim.lease_seconds);
                    span {
                        (say_html!(lang, board::claimed_by, agent = agent, since = since, sign = sign, lease = lease))
                    }
                }
            } @else if let Some(claim) = &card.expired_claim {
                div.claim #claim {
                    @let by = holder(cx.slug(), claim, false);
                    (by.avatar(lang))
                    @let agent = html! { strong { (by.name()) } };
                    @let when = relative_time(lang, claim.expires_at);
                    span { (say_html!(lang, board::claim_expired, agent = agent, when = when)) }
                }
            }
            dl {
                @if let Some(assignee) = &card.assignee {
                    @let by = person(cx.slug(), assignee, card.claim.as_ref());
                    dt { (say!(lang, board::assignee)) }
                    dd #assignee { (by.avatar(lang)) span { (by.name()) } }
                }
                @if card.priority != Priority::None {
                    dt { (say!(lang, board::priority)) }
                    dd { (view::priority(lang, card.priority, true)) }
                }
                @if !card.labels.is_empty() {
                    dt { (say!(lang, board::labels)) }
                    dd { @for text in &card.labels { (label(text)) } }
                }
                dt { (say!(lang, board::created)) }
                dd { (relative_time(lang, card.created_at)) }
                dt { (say!(lang, board::updated)) }
                dd { (relative_time(lang, card.updated_at)) }
            }
        }
    }
}

/// The cards, pages and frames it is linked to, and then what cites it in a text, which is not to be taken for what somebody
/// linked to it. Nothing if there are none.
fn linked(cx: &Cx, card: &Card, mentions: &Page<Mention>) -> Html {
    let lang = cx.lang;
    let none = card.blocked_by.is_empty()
        && card.blocks.is_empty()
        && card.pages.is_empty()
        && card.frames.is_empty();
    let cards = |title: &str, links: &[Link]| {
        html! {
            @if !links.is_empty() {
                section { h2 { (title) } (card_links(lang, cx.slug(), links)) }
            }
        }
    };
    html! {
        @if !none || !mentions.items.is_empty() {
            div.sheet.card-links {
                (cards(say!(lang, board::blocked_by), &card.blocked_by))
                (cards(say!(lang, board::blocks), &card.blocks))
                @if !card.pages.is_empty() {
                    section {
                        h2 { (say!(lang, board::pages)) }
                        ul.links {
                            @for page in &card.pages {
                                (page_link(lang, &page.title, &wiki::page_url(cx.slug(), &page.slug), page.archived))
                            }
                        }
                    }
                }
                @if !card.frames.is_empty() {
                    section {
                        h2 { (say!(lang, board::frames)) }
                        ul.links {
                            @for frame in &card.frames {
                                (page_link(lang, &frame.title, &canvas::frame_url(cx.slug(), &frame.id), frame.archived))
                            }
                        }
                    }
                }
                @if !mentions.items.is_empty() {
                    section {
                        h2 { (say!(lang, board::mentioned_in)) }
                        ul.links {
                            @for mention in &mentions.items {
                                @match mention {
                                    Mention::Card { card, .. } => (linked_card(lang, cx.slug(), card)),
                                    Mention::Page(page) => (page_link(lang, &page.title, &wiki::page_url(cx.slug(), &page.slug), page.archived)),
                                    Mention::Frame { frame, comment_id } => (page_link(lang, &frame.title, &canvas::comment_url(cx.slug(), &frame.id, comment_id), frame.archived)),
                                }
                            }
                        }
                        @if mentions.next_cursor.is_some() {
                            p { a href={ (cx.path("search")) "?q=" (card.key) } { (say!(lang, board::search_all_mentions)) } }
                        }
                    }
                }
            }
        }
    }
}

/// `15 min`, `2 h`, `1 h 30 min`, kept on one line.
fn duration(lang: Language, seconds: i64) -> String {
    let minutes = (seconds + 59) / 60;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => say!(lang, common::minutes, minutes = minutes),
        (hours, 0) => say!(lang, common::hours, hours = hours),
        (hours, minutes) => say!(
            lang,
            common::hours_and_minutes,
            hours = hours,
            minutes = minutes
        ),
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
    let (list, columns) = app
        .call(move |app| -> Result<_> {
            let events = events::list_joined(app, &actor, &slug, &filter, &PageRequest::default())?;
            Ok((events, boards::kinds(app, &actor, &slug)?))
        })
        .await?;
    let pending = card
        .expired_claim
        .as_ref()
        .filter(|claim| !claim.expiry_logged);
    Ok(html! {
        (activity_list(html! {
            @if let Some(claim) = pending {
                (activity_item(lang, 0, &holder(cx.slug(), claim, false), say_html!(lang, activity::this_card_expired), None, claim.expires_at))
            }
            @for event in &list.items {
                @let what = describe_card(lang, cx.slug(), &columns, event, None);
                (activity_item(lang, event.id, &activity::by(cx.slug(), event), what.unwrap_or_default(), activity::files_joined(event).as_ref(), event.created_at))
            }
        }))
        @if list.next_cursor.is_some() {
            p { a href={ (cx.path("activity")) "?subject_id=" (card.id) } { (say!(lang, board::full_history)) } }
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
        refused,
    }: Posted,
) -> WebResult<Response> {
    if expired {
        let back = Back::Unsent {
            text: &body,
            lost_images,
        };
        let (_, page) = card_page(&app, &cx, &reference, None, Some(back)).await?;
        return Ok(page.into_response());
    }
    let path = card_path(cx.slug(), &reference);
    let had_images = !images.is_empty();
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let (card, text) = (reference.clone(), body.clone());
    let refused = match refused {
        Some(refused) => refused,
        None => {
            let created = app.call(move |app| {
                comments::create_from_form(app, &actor, &slug, &card, text, &images)
            });
            let error = match created.await {
                Ok(created) => {
                    let to = format!("{path}#comment-{}", created.id);
                    return Ok(posted(&app, &cx, &path, &to));
                }
                Err(error) => error,
            };
            let Some((why, field)) = why_refused(cx.lang, &error, &body, true) else {
                return Err(error.into());
            };
            NotTaken {
                status: StatusCode::from_u16(error.status()).expect("a valid status"),
                why: why.into(),
                field,
                // A text about the images says so itself.
                lost_images: had_images && matches!(&error, Error::Invalid { field: "body", .. }),
            }
        }
    };
    // Back to the form, with what was written still in it.
    let back = Back::Refused {
        text: &body,
        why: Refused {
            message: &refused.why,
            field: refused.field,
        },
        lost_images: refused.lost_images,
    };
    let (_, page) = card_page(&app, &cx, &reference, None, Some(back)).await?;
    Ok((refused.status, page).into_response())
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
        place: None,
        cancel: None,
        reply: false,
    };
    Back::fill(back, &mut form);
    comment_form(cx.lang, &form)
}

// ---- Events and search ----

/// A text about the card of an event: with a link to it, or the one that says "the card", on its own page. They are two
/// texts, since what a language does to its words around a name and around "the card" differs.
macro_rules! of_card {
    ($lang:expr, $card:expr, $named:ident, $this:ident $(, $key:ident = $value:expr)*) => {
        match $card {
            Some(card) => say_html!($lang, activity::$named, card = card $(, $key = $value)*),
            None => say_html!($lang, activity::$this $(, $key = $value)*),
        }
    };
}

fn link_to(ws: &str, event: &Event) -> Html {
    let text = |key: &str| event.payload[key].as_str().unwrap_or("?");
    html! { a href=(card_path(ws, text("key"))) { span.key { (text("key")) } " " (text("title")) } }
}

/// What the columns are for, by their names: `boards::kinds`.
pub type Columns = HashMap<String, Kind>;

/// This module's events in the activity feed, continuing "<name> …". None if not its own.
pub fn describe(lang: Language, ws: &str, columns: &Columns, event: &Event) -> Option<Html> {
    let em = |key: &str| {
        let name = event.payload[key].as_str().unwrap_or("?");
        match (event.subject.kind.as_str(), key) {
            ("column", "name" | "from") => in_column(name, columns.get(name).copied()),
            _ => html! { em { (name) } },
        }
    };
    let (name, from, board) = (em("name"), em("from"), em("board"));
    Some(match (event.subject.kind.as_str(), event.verb.as_str()) {
        ("card", _) => return describe_card(lang, ws, columns, event, Some(&link_to(ws, event))),
        ("board", "created") => say_html!(lang, activity::created_board, name = name),
        ("board", "renamed") => say_html!(
            lang,
            activity::renamed_board_from_to,
            from = from,
            name = name
        ),
        ("board", "archived") => say_html!(lang, activity::archived_board, name = name),
        ("board", "restored") => {
            say_html!(lang, activity::restored_board_from_archive, name = name)
        }
        ("column", "created") => say_html!(
            lang,
            activity::created_column_on_board,
            name = name,
            board = board
        ),
        ("column", "renamed") => say_html!(
            lang,
            activity::renamed_column_from_to_on,
            from = from,
            name = name,
            board = board
        ),
        ("column", "reordered") => say_html!(
            lang,
            activity::reordered_column_on_board,
            name = name,
            board = board
        ),
        ("column", "deleted") => say_html!(
            lang,
            activity::deleted_column_from_board,
            name = name,
            board = board
        ),
        ("board", "moved") => say_html!(
            lang,
            activity::moved_board_to_project,
            name = name,
            from = from,
            to = em("to")
        ),
        ("workspace", "card_prefix_changed") => say_html!(
            lang,
            activity::changed_prefix_cards_from_to,
            from = from,
            prefix = em("prefix")
        ),
        _ => return None,
    })
}

/// A card's event, continuing "<name> …". Without its link on its own page.
fn describe_card(
    lang: Language,
    ws: &str,
    columns: &Columns,
    event: &Event,
    card: Option<&Html>,
) -> Option<Html> {
    let payload = &event.payload;
    let text = |key: &str| payload[key].as_str().unwrap_or("?");
    let em = |key: &str| html! { em { (text(key)) } };
    let place = |key: &str| in_column(text(key), columns.get(text(key)).copied());
    let (from, to, column) = (place("from"), place("to"), place("column"));
    let agent = activity::named(ws, text("agent"), payload["agent_id"].as_str());
    let project = |key: &str| html! { em { (payload["project"][key].as_str().unwrap_or("?")) } };
    Some(match event.verb.as_str() {
        "created" => of_card!(lang, card, card_created, this_card_created, column = column),
        "updated" => of_card!(
            lang,
            card,
            card_updated,
            this_card_updated,
            changes = changes(lang, payload)
        ),
        "moved" if payload["project"].is_object() => of_card!(
            lang,
            card,
            card_moved_to_project,
            this_card_moved_to_project,
            from = from,
            to = to,
            from_project = project("from"),
            to_project = project("to")
        ),
        "moved" => of_card!(
            lang,
            card,
            card_moved,
            this_card_moved,
            from = from,
            to = to
        ),
        "reordered" => of_card!(
            lang,
            card,
            card_reordered,
            this_card_reordered,
            column = column
        ),
        "archived" => of_card!(lang, card, card_archived, this_card_archived),
        "restored" => of_card!(lang, card, card_restored, this_card_restored),
        "claimed" if payload["to"].is_string() => of_card!(
            lang,
            card,
            card_claimed_and_moved,
            this_card_claimed_and_moved,
            from = from,
            to = to
        ),
        "claimed" => of_card!(lang, card, card_claimed, this_card_claimed),
        "released"
            if payload["to"].is_string()
                && event.actor.id.as_deref() != payload["agent_id"].as_str() =>
        {
            of_card!(
                lang,
                card,
                card_released_from_and_moved_back,
                this_card_released_from_and_moved_back,
                agent = agent,
                from = from,
                to = to
            )
        }
        "released" if payload["to"].is_string() => of_card!(
            lang,
            card,
            card_released_and_moved_back,
            this_card_released_and_moved_back,
            from = from,
            to = to
        ),
        "released" if event.actor.id.as_deref() != payload["agent_id"].as_str() => of_card!(
            lang,
            card,
            card_released_from,
            this_card_released_from,
            agent = agent
        ),
        "released" => of_card!(lang, card, card_released, this_card_released),
        "completed" if payload["project"].is_object() => of_card!(
            lang,
            card,
            card_completed_in_project,
            this_card_completed_in_project,
            from = from,
            to = to,
            from_project = project("from"),
            to_project = project("to")
        ),
        "completed" => of_card!(
            lang,
            card,
            card_completed,
            this_card_completed,
            from = from,
            to = to
        ),
        "claim_expired" => {
            let at = text("expired_at").parse::<jiff::Timestamp>().ok();
            let at = at.map(|at| Timestamp(at.as_millisecond()));
            // The event may have been written long after, by the next change to the board.
            let late = at.filter(|at| event.created_at.0 - at.0 > 60_000);
            html! { (of_card!(lang, card, card_expired, this_card_expired)) @if let Some(at) = late { " " (relative_time(lang, at)) } }
        }
        "commented" => of_card!(lang, card, card_commented, this_card_commented),
        "comment_edited" => of_card!(lang, card, card_comment_edited, this_card_comment_edited),
        "blocked" | "unblocked" => {
            let part = |key: &str| payload["blocker"][key].as_str().unwrap_or("?");
            let blocker =
                html! { a href=(card_path(ws, part("key"))) { (part("key")) " " (part("title")) } };
            if event.verb == "blocked" {
                of_card!(
                    lang,
                    card,
                    card_blocked,
                    this_card_blocked,
                    blocker = blocker
                )
            } else {
                of_card!(
                    lang,
                    card,
                    card_unblocked,
                    this_card_unblocked,
                    blocker = blocker
                )
            }
        }
        "page_linked" | "page_unlinked" => {
            let part = |key: &str| payload["page"][key].as_str().unwrap_or("?");
            let page = html! { a href=(wiki::page_url(ws, part("id"))) { (part("title")) } };
            if event.verb == "page_linked" {
                of_card!(
                    lang,
                    card,
                    card_page_linked,
                    this_card_page_linked,
                    page = page
                )
            } else {
                of_card!(
                    lang,
                    card,
                    card_page_unlinked,
                    this_card_page_unlinked,
                    page = page
                )
            }
        }
        "frame_linked" | "frame_unlinked" => {
            let part = |key: &str| payload["frame"][key].as_str().unwrap_or("?");
            let frame = html! { a href=(canvas::frame_url(ws, part("id"))) { (part("title")) } };
            if event.verb == "frame_linked" {
                of_card!(
                    lang,
                    card,
                    card_frame_linked,
                    this_card_frame_linked,
                    frame = frame
                )
            } else {
                of_card!(
                    lang,
                    card,
                    card_frame_unlinked,
                    this_card_frame_unlinked,
                    frame = frame
                )
            }
        }
        "file_attached" if let Some(count) = activity::file_count(event) => of_card!(
            lang,
            card,
            card_files_attached,
            this_card_files_attached,
            count = count
        ),
        "mentioned" => {
            let part = |key: &str| payload["in"][key].as_str().unwrap_or("?");
            let place = match part("kind") {
                "page" => html! { a href=(wiki::page_url(ws, part("id"))) { (part("title")) } },
                "frame" => {
                    let comment = payload["source_id"].as_str().unwrap_or("?");
                    html! { a href=(canvas::comment_url(ws, part("id"), comment)) { (part("title")) } }
                }
                _ => {
                    html! { a href=(card_path(ws, part("key"))) { (part("key")) " " (part("title")) } }
                }
            };
            of_card!(
                lang,
                card,
                card_mentioned,
                this_card_mentioned,
                place = place
            )
        }
        "file_attached" => of_card!(
            lang,
            card,
            card_file_attached,
            this_card_file_attached,
            file = em("file")
        ),
        "file_removed" => of_card!(
            lang,
            card,
            card_file_removed,
            this_card_file_removed,
            file = em("file")
        ),
        _ => return None,
    })
}

/// `the title and the priority (medium → high)`.
fn changes(lang: Language, payload: &serde_json::Value) -> Html {
    let changes = &payload["changes"];
    let assignee = |key: &str| {
        let name = changes["assignee"][key].as_str();
        name.unwrap_or(say!(lang, board::changed_no_one))
    };
    let priority = |key: &str| {
        serde_json::from_value(changes["priority"][key].clone())
            .ok()
            .and_then(|value| priority_words(lang, value))
            .unwrap_or(say!(lang, board::changed_no_priority))
    };
    let mut parts = Vec::new();
    for (field, name) in [
        ("title", say!(lang, board::changed_title)),
        ("description", say!(lang, board::changed_description)),
        ("labels", say!(lang, board::changed_labels)),
    ] {
        if !changes[field].is_null() {
            parts.push(name.to_owned());
        }
    }
    if !changes["priority"].is_null() {
        parts.push(say!(
            lang,
            activity::change_from_to,
            what = say!(lang, board::changed_priority),
            from = priority("from"),
            to = priority("to")
        ));
    }
    if !changes["assignee"].is_null() {
        parts.push(say!(
            lang,
            activity::change_from_to,
            what = say!(lang, board::changed_assignee),
            from = assignee("from"),
            to = assignee("to")
        ));
    }
    html! { (listed(lang, &parts)) }
}

/// What this module's search results are called, and where they open. None if not its own.
pub fn link(lang: Language, ws: &str, kind: &str, id: &str) -> Option<(&'static str, String)> {
    (kind == "card").then(|| (say!(lang, board::found_card), card_path(ws, id)))
}
