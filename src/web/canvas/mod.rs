//! The canvases of a project, one with its frames on it, and the page of a frame with its versions.
//!
//! - Whatever changes is in a list of the frames, which is a live region, and all that there is without a script.
//!   `assets/canvas/canvas.js` puts them on the surface, and only touches what the list says is different: a frame that is swapped
//!   would start again.
//! - It writes where a frame is (`place`), and what people say on one (`comments`). What a frame shows comes from `document`,
//!   and from nowhere else.

pub(super) mod comments;
mod document;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Redirect, Response};
use axum::routing::{get, post};
use maud::{Html, html};
use serde::Deserialize;

use super::activity::{author, back_to_latest, older};
use super::board::card_links;
use super::wiki::what;
use super::{CsrfForm, Cx, View, WebResult};
use crate::http::segment;
use crate::page::{MAX_LIMIT, Page, PageRequest};
use crate::service::canvas::comments::{Mark, marks};
use crate::service::canvas::frames::{self, Frame, FramePatch, FrameView};
use crate::service::canvas::versions::{self, VersionInfo};
use crate::service::canvas::{self, Canvas, Filter, Refusal};
use crate::service::events::Event;
use crate::service::projects::ProjectRef;
use crate::service::{Actor, Role};
use crate::texts::{say, say_html};
use crate::ui::brand::{self, symbol};
use crate::ui::canvas::{
    CanvasItem, FrameItem, May, Surface, assets, canvas_list, frame_list, one_frame, surface,
};
use crate::ui::connect::which_project;
use crate::ui::empty_state;
use crate::ui::frame_comments::Pin;
use crate::ui::shell::{Nav, following, page_header};
use crate::ui::wiki::{VersionItem, breadcrumb, byline, version_list};
use crate::{App, Error, Language, Result};

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/canvas", get(home))
        .route("/w/{ws}/canvas/list", get(home_list))
        .route("/w/{ws}/p/{project}/canvas", get(home))
        .route("/w/{ws}/p/{project}/canvas/list", get(home_list))
        .route("/w/{ws}/canvases/{canvas}", get(show))
        .route("/w/{ws}/canvases/{canvas}/frames", get(show_frames))
        .route("/w/{ws}/frames/{frame}", get(frame))
        .route("/w/{ws}/frames/{frame}/content", get(frame_content))
        .route("/w/{ws}/frames/{frame}/around", get(frame_around))
        .route("/w/{ws}/frames/{frame}/place", post(place))
        .route("/w/{ws}/frames/{frame}/versions", get(history))
        .route("/w/{ws}/frames/{frame}/versions/{version}", get(version))
        .route(
            "/w/{ws}/frames/{frame}/versions/{version}/document",
            get(document::show),
        )
        .route(
            "/w/{ws}/frames/{frame}/versions/{version}/pins",
            get(version_pins),
        )
        .merge(comments::router())
}

/// The address of a canvas, by its slug or its id.
fn canvas_url(ws: &str, canvas: &str) -> String {
    format!("/w/{ws}/canvases/{}", segment(canvas))
}

/// The address of a frame's own page.
pub fn frame_url(ws: &str, id: &str) -> String {
    format!("/w/{ws}/frames/{}", segment(id))
}

/// The address of what is said on a frame.
fn comments_url(ws: &str, frame: &str) -> String {
    format!("{}/comments", frame_url(ws, frame))
}

/// The address of a comment on a frame, or of an answer to one.
pub fn comment_url(ws: &str, frame: &str, comment: &str) -> String {
    let comment = segment(comment);
    format!("{}/{comment}#comment-{comment}", comments_url(ws, frame))
}

fn version_url(ws: &str, frame: &str, version: i64) -> String {
    format!("{}/versions/{version}", frame_url(ws, frame))
}

/// What an `<iframe>` of a page of this session shows.
fn document_url(cx: &Cx, frame: &str, version: i64) -> String {
    let proof = document::proof(&cx.session.csrf, frame, version);
    let page = version_url(cx.slug(), frame, version);
    format!("{page}/document?proof={proof}")
}

/// Runs a service call as the person looking.
async fn call<T: Send + 'static>(
    app: &App,
    cx: &Cx,
    f: impl FnOnce(&App, &Actor, &str) -> Result<T> + Send + 'static,
) -> WebResult<T> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    Ok(app.call(move |app| f(app, &actor, &slug)).await?)
}

/// All that a list has, which is bounded.
fn all<T>(mut list: impl FnMut(&PageRequest) -> Result<Page<T>>) -> Result<Vec<T>> {
    let mut request = PageRequest {
        limit: Some(MAX_LIMIT),
        cursor: None,
    };
    let mut found = Vec::new();
    loop {
        let page = list(&request)?;
        found.extend(page.items);
        match page.next_cursor {
            Some(cursor) => request.cursor = Some(cursor),
            None => return Ok(found),
        }
    }
}

// ---- The canvases of a project ----

async fn load_list(app: &App, cx: &Cx) -> WebResult<Html> {
    let lang = cx.lang;
    let project = cx.asked_or_first();
    let id = project.id.clone();
    let (current, archived) = call(app, cx, move |app, actor, ws| {
        let of = |archived| {
            let filter = Filter {
                project: Some(id.clone()),
                archived,
            };
            all(|page| canvas::list(app, actor, ws, &filter, page))
        };
        Ok((of(false)?, of(true)?))
    })
    .await?;
    let list = |canvases: &[Canvas]| {
        let items: Vec<CanvasItem> = canvases
            .iter()
            .map(|canvas| CanvasItem {
                id: &canvas.id,
                name: &canvas.name,
                href: canvas_url(cx.slug(), &canvas.slug),
                frames: canvas.frames,
                open_comments: canvas.open_comments,
                at: canvas.updated_at,
            })
            .collect();
        canvas_list(lang, &items)
    };
    Ok(html! {
        @if project.archived { p.notice { (say!(lang, canvas::project_archived)) } }
        @if !current.is_empty() { (list(&current)) } @else if !project.archived { (no_canvases(lang, project)) }
        @if !archived.is_empty() {
            @if !project.archived { h2.apart-heading { (say!(lang, canvas::archived_canvases)) } }
            (list(&archived))
        }
    })
}

/// Of a new project, or of a workspace.
fn no_canvases(lang: Language, project: &ProjectRef) -> Html {
    let text = html! {
        (say!(lang, canvas::agents_make_canvases))
        @if let Some(slug) = project.told() { " " (which_project(lang, slug)) }
    };
    html! {
        div.sheet.blank {
            (symbol(brand::State::Hungry))
            (empty_state(say!(lang, canvas::no_canvases), text))
        }
    }
}

async fn home(State(app): State<App>, cx: Cx) -> WebResult<Response> {
    let project = cx.asked_or_first();
    if !cx.is_at(project) {
        return Ok(cx.to_place(project, "canvas"));
    }
    let list = load_list(&app, &cx).await?;
    let title = say!(cx.lang, shell::canvas);
    let content = html! {
        (assets(false))
        (page_header(cx.lang, title, true))
        (cx.live_in(project, "canvas/list", &["canvas", "frame"], list))
    };
    let page = cx.page_in(project, title, Nav::Canvas, content);
    Ok(cx.answer_in(&app, project, page))
}

async fn home_list(State(app): State<App>, cx: Cx) -> WebResult<Html> {
    load_list(&app, &cx).await
}

// ---- A canvas ----

/// What says why nothing here changes any more.
fn archived_notice(lang: Language, canvas: &Canvas) -> Html {
    html! {
        @if canvas.project.archived { p.notice { (say!(lang, canvas::project_archived)) } }
        @else if canvas.archived_at.is_some() { p.notice { (say!(lang, canvas::canvas_archived)) } }
    }
}

/// Members move frames and comment on them, on a canvas that takes changes.
fn may(cx: &Cx, canvas: &Canvas) -> May {
    let changes = cx.access.role >= Role::Member && canvas.archived_at.is_none();
    May {
        place: changes,
        comment: changes,
    }
}

/// A canvas with its frames, and what is said on them.
struct Furnished {
    canvas: Canvas,
    frames: Vec<Frame>,
    marks: Vec<Mark>,
}

async fn load_frames(app: &App, cx: &Cx, canvas: String) -> WebResult<Furnished> {
    call(app, cx, move |app, actor, ws| {
        let canvas = canvas::get(app, actor, ws, &canvas)?;
        // Of an archived canvas, all of them are.
        let archived = canvas.archived_at.is_some();
        let frames = all(|page| frames::list(app, actor, ws, &canvas.id, archived, page))?;
        let ids: Vec<&str> = frames.iter().map(|frame| frame.id.as_str()).collect();
        let marks = marks(app, actor, ws, &ids)?;
        Ok(Furnished {
            canvas,
            frames,
            marks,
        })
    })
    .await
}

/// `marks` has what is said on it, and maybe on others.
fn frame_item<'a>(cx: &Cx, frame: &'a Frame, marks: &'a [Mark]) -> FrameItem<'a> {
    let ws = cx.slug();
    let pins = marks.iter().filter(|mark| mark.frame == frame.id);
    let pins = pins.filter_map(|mark| {
        Some(Pin {
            id: &mark.id,
            number: mark.number,
            by: &mark.author.name,
            href: format!("{}/{}", comments_url(ws, &frame.id), mark.id),
            version: mark.version,
            old: mark.version < frame.version,
            resolved: mark.resolved,
            at: mark.point?,
        })
    });
    let mut pins: Vec<Pin> = pins.collect();
    // In the order they were made, for the keyboard.
    pins.sort_unstable_by_key(|pin| pin.number);
    FrameItem {
        id: &frame.id,
        title: &frame.title,
        href: frame_url(ws, &frame.id),
        document: document_url(cx, &frame.id, frame.version),
        place: format!("{}/place", frame_url(ws, &frame.id)),
        area: frame.area,
        version: frame.version,
        by: author(ws, &frame.updated_by),
        open_comments: frame.open_comments,
        pins,
    }
}

fn render_frames(cx: &Cx, furnished: &Furnished) -> Html {
    let lang = cx.lang;
    let Furnished {
        canvas,
        frames,
        marks,
    } = furnished;
    let items = frames.iter().map(|frame| frame_item(cx, frame, marks));
    let items: Vec<FrameItem> = items.collect();
    html! {
        (archived_notice(lang, canvas))
        @if items.is_empty() {
            div.sheet.blank { (empty_state(say!(lang, canvas::no_frames), html! { (say!(lang, canvas::no_frames_hint)) })) }
        }
        (frame_list(lang, &items, may(cx, canvas)))
    }
}

async fn show(
    State(app): State<App>,
    cx: Cx,
    Path((_, asked)): Path<(String, String)>,
) -> WebResult<Response> {
    let furnished = load_frames(&app, &cx, asked.clone()).await?;
    let canvas = &furnished.canvas;
    let url = canvas_url(cx.slug(), &canvas.slug);
    if canvas.slug != asked {
        // Not a permanent redirect: another canvas may take that slug.
        return Ok(Redirect::temporary(&url).into_response());
    }
    let lang = cx.lang;
    let list = render_frames(&cx, &furnished);
    let may_comment = may(&cx, canvas).comment;
    let live = format!("{}/frames", canvas_url(cx.slug(), &canvas.id));
    let content = html! {
        (assets(true))
        div.canvas-page {
            div.page-header {
                (breadcrumb(lang, &[(say!(lang, shell::canvas), cx.place(&canvas.project, "canvas"))]))
                h1 { (canvas.name) }
                (following(lang))
            }
            (cx.live(&live, &["frame", "canvas", "placed"], list))
            (surface(lang, &Surface { name: &canvas.name, csrf: &cx.session.csrf, may_comment }))
            (comments::panel(&cx, may_comment))
        }
    };
    let page = cx.page_in(&canvas.project, &canvas.name, Nav::Canvas, content);
    Ok(cx.answer_in(&app, &canvas.project, page))
}

async fn show_frames(
    State(app): State<App>,
    cx: Cx,
    Path((_, canvas)): Path<(String, String)>,
) -> WebResult<Html> {
    let furnished = load_frames(&app, &cx, canvas).await?;
    Ok(render_frames(&cx, &furnished))
}

#[derive(Deserialize)]
struct Place {
    x: i64,
    y: i64,
    width: i64,
    height: i64,
}

/// Where somebody put a frame. Nothing, or for the script to say, why it did not stay there.
async fn place(
    State(app): State<App>,
    cx: Cx,
    Path((_, frame)): Path<(String, String)>,
    CsrfForm(to): CsrfForm<Place>,
) -> WebResult<Response> {
    let patch = FramePatch {
        x: Some(to.x),
        y: Some(to.y),
        width: Some(to.width),
        height: Some(to.height),
        ..FramePatch::default()
    };
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let moved = app.call(move |app| frames::update(app, &actor, &slug, &frame, patch));
    let lang = cx.lang;
    let (status, why) = match moved.await {
        Ok(_) => return Ok(StatusCode::NO_CONTENT.into_response()),
        Err(Error::Forbidden(_)) => (StatusCode::FORBIDDEN, say!(lang, canvas::only_members_move)),
        Err(
            Error::Project(_) | Error::Canvas(Refusal::CanvasArchived(_) | Refusal::FrameArchived),
        ) => (StatusCode::CONFLICT, say!(lang, canvas::archived_stays)),
        Err(Error::Invalid { .. }) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            say!(lang, canvas::no_such_place),
        ),
        Err(other) => return Err(other.into()),
    };
    Ok((status, Json(why)).into_response())
}

// ---- A frame ----

/// The frame, and the first of its versions.
struct Loaded {
    view: FrameView,
    marks: Vec<Mark>,
    versions: Page<VersionInfo>,
}

async fn load(app: &App, cx: &Cx, id: String, request: PageRequest) -> WebResult<Loaded> {
    call(app, cx, move |app, actor, ws| {
        Ok(Loaded {
            view: frames::get(app, actor, ws, &id, false)?,
            versions: versions::versions(app, actor, ws, &id, &request)?,
            marks: marks(app, actor, ws, &[&id])?,
        })
    })
    .await
}

/// The way to a frame: its project's canvases, and the one that it is on.
fn way(cx: &Cx, frame: &Frame) -> Vec<(String, String)> {
    let canvas = canvas_url(cx.slug(), &frame.canvas.slug);
    vec![
        (
            say!(cx.lang, shell::canvas).into(),
            cx.place(&frame.project, "canvas"),
        ),
        (frame.canvas.name.clone(), canvas),
    ]
}

fn path_row(cx: &Cx, steps: &[(String, String)], live: bool) -> Html {
    let steps: Vec<(&str, String)> = steps
        .iter()
        .map(|(title, href)| (title.as_str(), href.clone()))
        .collect();
    html! {
        div.page-header { (breadcrumb(cx.lang, &steps)) @if live { (following(cx.lang)) } }
    }
}

/// The buttons above a frame on a page of its own.
fn may_on(cx: &Cx, frame: &Frame) -> May {
    May {
        place: false,
        comment: comments::may_comment(cx, frame),
    }
}

/// What is said of it above it.
fn render_frame(cx: &Cx, frame: &Frame, marks: &[Mark]) -> Html {
    let lang = cx.lang;
    let on_canvas = format!(
        "{}#frame-{}",
        canvas_url(cx.slug(), &frame.canvas.slug),
        frame.id
    );
    html! {
        (path_row(cx, &way(cx, frame), true))
        h1.page-heading { (frame.title) }
        @if frame.archived_at.is_some() { p.notice { (say!(lang, canvas::frame_archived)) } }
        section.page-meta aria-label=(say!(lang, canvas::about_this_frame)) {
            (byline(lang, &author(cx.slug(), &frame.updated_by), say_html!(lang, canvas::published_version, number = frame.version), frame.updated_at))
            @if frame.version > 1 {
                (byline(lang, &author(cx.slug(), &frame.author), html! { (say!(lang, wiki::created)) }, frame.created_at))
            }
            @if frame.open_comments > 0 { a href={ (frame_url(cx.slug(), &frame.id)) "#comments" } { (say!(lang, canvas::open_comments, count = frame.open_comments)) } }
            @if frame.archived_at.is_none() { a href=(on_canvas) { (say!(lang, canvas::show_on_canvas)) } }
        }
        (frame_list(lang, &[frame_item(cx, frame, marks)], may_on(cx, frame)))
    }
}

/// The frame, live, under what is said of it, and the panel for what is said on it.
fn show_frame(cx: &Cx, frame: &Frame, marks: &[Mark]) -> Html {
    let url = frame_url(cx.slug(), &frame.id);
    html! {
        (cx.live(&format!("{url}/content"), &["frame", "canvas"], render_frame(cx, frame, marks)))
        (one_frame(cx.lang, &frame_item(cx, frame, marks)))
        (comments::panel(cx, comments::may_comment(cx, frame)))
    }
}

/// What is around it: its cards, and its versions.
fn render_around(cx: &Cx, loaded: &Loaded) -> Html {
    let lang = cx.lang;
    let cards = &loaded.view.cards;
    html! {
        @if !cards.is_empty() {
            section.sheet.around { h2 { (say!(lang, canvas::cards)) } (card_links(lang, cx.slug(), cards)) }
        }
        h2.apart-heading { (say!(lang, canvas::history)) }
        (render_versions(cx, loaded))
    }
}

fn render_versions(cx: &Cx, loaded: &Loaded) -> Html {
    let frame = &loaded.view.frame;
    let versions = &loaded.versions;
    let addresses: Vec<String> = versions
        .items
        .iter()
        .map(|version| version_url(cx.slug(), &frame.id, version.version))
        .collect();
    let items: Vec<VersionItem> = versions
        .items
        .iter()
        .zip(&addresses)
        .map(|(version, href)| VersionItem {
            number: version.version,
            href,
            current: version.version == frame.version,
            diff: None,
            since: None,
            what: what(cx.lang, version.restored_from, version.summary.as_deref()),
            by: author(cx.slug(), &version.author),
            at: version.created_at,
        })
        .collect();
    html! {
        (version_list(cx.lang, &items))
        @if let Some(cursor) = &versions.next_cursor {
            p.older { a href={ (frame_url(cx.slug(), &frame.id)) "/versions?cursor=" (cursor) } { (older(cx.lang)) } }
        }
    }
}

fn page(cx: &Cx, frame: &Frame, title: &str, content: Html) -> Html {
    let content = html! { (assets(true)) div.frame-page { (content) } };
    let view = View {
        project: Some(&frame.project),
        ..View::new(title, Nav::Canvas)
    };
    cx.show(&view, content)
}

fn show_page(app: &App, cx: &Cx, frame: &Frame, title: &str, content: Html) -> Response {
    cx.answer_in(app, &frame.project, page(cx, frame, title, content))
}

async fn frame(
    State(app): State<App>,
    cx: Cx,
    Path((_, id)): Path<(String, String)>,
) -> WebResult<Response> {
    let loaded = load(&app, &cx, id, PageRequest::default()).await?;
    let frame = &loaded.view.frame;
    let url = frame_url(cx.slug(), &frame.id);
    let content = html! {
        (show_frame(&cx, frame, &loaded.marks))
        (comments::section(&app, &cx, frame, &loaded.marks).await?)
        (cx.live(&format!("{url}/around"), &["frame", "card"], render_around(&cx, &loaded)))
    };
    Ok(show_page(&app, &cx, frame, &frame.title, content))
}

async fn frame_content(
    State(app): State<App>,
    cx: Cx,
    Path((_, id)): Path<(String, String)>,
) -> WebResult<Html> {
    let loaded = load(&app, &cx, id, PageRequest::default()).await?;
    Ok(render_frame(&cx, &loaded.view.frame, &loaded.marks))
}

async fn frame_around(
    State(app): State<App>,
    cx: Cx,
    Path((_, id)): Path<(String, String)>,
) -> WebResult<Html> {
    let loaded = load(&app, &cx, id, PageRequest::default()).await?;
    Ok(render_around(&cx, &loaded))
}

/// The versions before the ones that the frame's page has.
async fn history(
    State(app): State<App>,
    cx: Cx,
    Path((_, id)): Path<(String, String)>,
    Query(request): Query<PageRequest>,
) -> WebResult<Response> {
    let lang = cx.lang;
    let loaded = load(&app, &cx, id, request).await?;
    let frame = &loaded.view.frame;
    let url = frame_url(cx.slug(), &frame.id);
    let mut steps = way(&cx, frame);
    steps.push((frame.title.clone(), url.clone()));
    let title = say!(lang, wiki::versions_of, title = frame.title);
    let content = html! {
        (path_row(&cx, &steps, false))
        h1.page-heading { (say!(lang, wiki::versions)) }
        (render_versions(&cx, &loaded))
        p.older { a href=(url) { (back_to_latest(lang)) } }
    };
    Ok(show_page(&app, &cx, frame, &title, content))
}

/// A frame, one of its versions, and what was said on that one.
async fn load_version(
    app: &App,
    cx: &Cx,
    id: String,
    number: i64,
) -> WebResult<(Frame, VersionInfo, Vec<Mark>)> {
    call(app, cx, move |app, actor, ws| {
        let frame = frames::get(app, actor, ws, &id, false)?.frame;
        let version = versions::version(app, actor, ws, &id, number)?.info;
        let mut marks = marks(app, actor, ws, &[&id])?;
        marks.retain(|mark| mark.version == number);
        Ok((frame, version, marks))
    })
    .await
}

fn version_item<'a>(
    cx: &Cx,
    frame: &'a Frame,
    version: &'a VersionInfo,
    marks: &'a [Mark],
) -> FrameItem<'a> {
    let mut item = FrameItem {
        document: document_url(cx, &frame.id, version.version),
        version: version.version,
        by: author(cx.slug(), &version.author),
        ..frame_item(cx, frame, marks)
    };
    for pin in &mut item.pins {
        pin.old = false;
    }
    item
}

/// What of the page of a version follows what is said.
async fn version_pins(
    State(app): State<App>,
    cx: Cx,
    Path((_, id, version)): Path<(String, String, String)>,
) -> WebResult<Html> {
    let number: i64 = version.parse().map_err(|_| Error::NotFound("version"))?;
    let (frame, version, marks) = load_version(&app, &cx, id, number).await?;
    let item = version_item(&cx, &frame, &version, &marks);
    Ok(frame_list(cx.lang, &[item], may_on(&cx, &frame)))
}

/// A version as it was, live too.
async fn version(
    State(app): State<App>,
    cx: Cx,
    Path((_, id, version)): Path<(String, String, String)>,
) -> WebResult<Response> {
    let lang = cx.lang;
    let number: i64 = version.parse().map_err(|_| Error::NotFound("version"))?;
    let (frame, version, marks) = load_version(&app, &cx, id, number).await?;
    let url = frame_url(cx.slug(), &frame.id);
    let mut steps = way(&cx, &frame);
    steps.push((frame.title.clone(), url.clone()));
    let item = version_item(&cx, &frame, &version, &marks);
    let pins = frame_list(lang, &[item], may_on(&cx, &frame));
    let item = version_item(&cx, &frame, &version, &marks);
    let did = what(lang, version.restored_from, version.summary.as_deref());
    let title = say!(
        lang,
        wiki::title_with_version,
        title = frame.title,
        number = number
    );
    let content = html! {
        (path_row(&cx, &steps, false))
        h1.page-heading { (frame.title) }
        @if number != frame.version {
            p.notice { (say_html!(lang, canvas::old_version; current: |text| html! { a href=(url) { (text) } })) }
        }
        section.page-meta aria-label=(say!(lang, canvas::about_this_frame)) {
            (byline(lang, &author(cx.slug(), &version.author), say_html!(lang, canvas::published_version, number = number), version.created_at))
            @if version.summary.is_some() || version.restored_from.is_some() { span.what { (did) } }
            a href={ (url) "/versions" } { (say!(lang, wiki::all_versions)) }
        }
        (cx.live(&format!("{}/pins", version_url(cx.slug(), &frame.id, number)), &["frame"], pins))
        (one_frame(lang, &item))
        (comments::panel(&cx, comments::may_comment(&cx, &frame)))
    };
    Ok(show_page(&app, &cx, &frame, &title, content))
}

// ---- In the feed and the search ----

/// The sentences of this module's events. None if it is not one of them.
pub fn describe(lang: Language, ws: &str, event: &Event) -> Option<Html> {
    let payload = &event.payload;
    let text = |key: &str| payload[key].as_str().unwrap_or("?");
    let em = |key: &str| html! { em { (text(key)) } };
    if event.subject.kind == "canvas" {
        let name = html! { a href=(canvas_url(ws, &event.subject.id)) { (text("name")) } };
        return Some(match event.verb.as_str() {
            "created" => say_html!(lang, activity::created_canvas, name = name),
            "renamed" => {
                say_html!(
                    lang,
                    activity::renamed_canvas,
                    from = em("from"),
                    name = name
                )
            }
            "slug_changed" => say_html!(
                lang,
                activity::changed_canvas_address,
                name = name,
                from = em("from"),
                to = em("to")
            ),
            "archived" => say_html!(lang, activity::archived_canvas, name = name),
            "unarchived" => say_html!(lang, activity::unarchived_canvas, name = name),
            _ => return None,
        });
    }
    if event.subject.kind != "frame" {
        return None;
    }
    let href = match payload["comment_id"].as_str() {
        Some(comment) => comment_url(ws, &event.subject.id, comment),
        None => frame_url(ws, &event.subject.id),
    };
    let frame = html! { a href=(href) { (text("title")) } };
    let number = payload["version"].as_i64().unwrap_or(1);
    // Why, which ends the sentence about a version.
    let why = html! { @if let Some(summary) = payload["summary"].as_str() { ": " (summary) } };
    Some(match event.verb.as_str() {
        "created" => {
            let canvas = &payload["canvas"];
            let of = |key: &str| canvas[key].as_str().unwrap_or("?");
            let canvas = html! { a href=(canvas_url(ws, of("id"))) { (of("name")) } };
            html! { (say_html!(lang, activity::created_frame, frame = frame, canvas = canvas)) (why) }
        }
        "published" => html! {
            (say_html!(lang, activity::published_frame, number = number, frame = frame)) (why)
        },
        "restored" => {
            let old = payload["restored_from"].as_i64().unwrap_or(0);
            html! {
                (say_html!(lang, activity::restored_frame, old = old, frame = frame, number = number)) (why)
            }
        }
        "renamed" => say_html!(
            lang,
            activity::renamed_frame,
            from = em("from"),
            frame = frame
        ),
        "archived" => say_html!(lang, activity::archived_frame, frame = frame),
        "unarchived" => say_html!(lang, activity::unarchived_frame, frame = frame),
        "commented" if payload["reply_to_id"].is_string() => {
            say_html!(lang, activity::replied_on_frame, frame = frame)
        }
        "commented" => say_html!(lang, activity::commented_on_frame, frame = frame),
        "comment_edited" => say_html!(lang, activity::edited_comment_on_frame, frame = frame),
        "comment_resolved" => say_html!(lang, activity::resolved_comment_on_frame, frame = frame),
        "comment_reopened" => say_html!(lang, activity::reopened_comment_on_frame, frame = frame),
        _ => return None,
    })
}

/// What this module's search results are called, and where they open. None if not its own.
pub fn link(lang: Language, ws: &str, kind: &str, id: &str) -> Option<(&'static str, String)> {
    (kind == "frame").then(|| (say!(lang, search::found_frame), frame_url(ws, id)))
}
