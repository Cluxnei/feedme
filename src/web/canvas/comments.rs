//! What people say on a frame: all of it on the frame's page, and a page for each comment, where it is answered, resolved and
//! edited. `assets/canvas/canvas.js` shows the same over the frame: it takes a comment out of its page, and posts the same forms,
//! but asks for an answer in JSON, so that no page is left.
//!
//! Where a new comment points at is in the address that its form posts to (`Asked`), so that it is still there after a
//! login. What was written is in no address.

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Json, Redirect, Response};
use axum::routing::{get, post};
use maud::{Html, html};
use serde::Deserialize;

use super::{call, comments_url, frame_url, page, path_row, show_frame, version_url, way};
use crate::page::{Page, PageRequest};
use crate::service::Role;
use crate::service::canvas::Refusal;
use crate::service::canvas::comments::{self, Comment, CommentPatch, Mark, NewComment};
use crate::service::canvas::comments::{State as Which, Thread};
use crate::service::canvas::frames::{self, Frame};
use crate::service::projects::ProjectRef;
use crate::texts::say;
use crate::ui::comment::{CommentForm, comment, comment_form};
use crate::ui::form::Refused;
use crate::ui::frame_comments::{
    OldVersion, Thread as ThreadItem, listed_thread, talk, thread, thread_view,
};
use crate::web::board::person;
use crate::web::comments::{Back, Posted, Unsent, lines, posted, why_refused};
use crate::web::wiki::render_body;
use crate::web::{CsrfForm, Cx, WebError, WebResult};
use crate::{App, Error, Language, Result};

/// How many comments the page of a frame has, with their answers. The others are pages away.
const OPEN: usize = 20;
const RESOLVED: usize = 10;

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/frames/{frame}/comments", get(show_all).post(add))
        .route("/w/{ws}/frames/{frame}/comments/list", get(show_list))
        // One about a point: another address, so that the browser keeps what is begun of both.
        .route(
            "/w/{ws}/frames/{frame}/comments/at",
            get(show_all).post(add),
        )
        .route(
            "/w/{ws}/frames/{frame}/comments/{comment}",
            get(show_one).post(answer),
        )
        .route(
            "/w/{ws}/frames/{frame}/comments/{comment}/thread",
            get(show_thread),
        )
        .route(
            "/w/{ws}/frames/{frame}/comments/{comment}/state",
            post(set_state),
        )
        .route(
            "/w/{ws}/frames/{frame}/comments/{comment}/edit",
            get(edit).post(save),
        )
}

/// The page of a comment with its answers.
fn thread_url(ws: &str, frame: &str, comment: &str) -> String {
    format!("{}/{comment}", comments_url(ws, frame))
}

/// Why nothing can be said on a frame any more, if that is so.
fn takes_none(lang: Language, frame: &Frame) -> Option<&'static str> {
    let refused = frame.must_be_active().err()?;
    why_not(lang, &refused).map(|(_, why)| why)
}

/// What there is to say to who wrote something that was not accepted, unless it is about the text.
fn why_not(lang: Language, error: &Error) -> Option<(StatusCode, &'static str)> {
    let why = match error {
        Error::Project(_) => say!(lang, canvas::project_takes_none),
        Error::Canvas(Refusal::CanvasArchived(_)) => say!(lang, canvas::canvas_takes_none),
        Error::Canvas(Refusal::FrameArchived) => say!(lang, canvas::frame_takes_none),
        Error::Canvas(Refusal::TooManyReplies) => say!(lang, canvas::too_many_replies),
        Error::Forbidden(_) => {
            return Some((
                StatusCode::FORBIDDEN,
                say!(lang, canvas::only_members_comment),
            ));
        }
        _ => return None,
    };
    Some((StatusCode::CONFLICT, why))
}

pub(super) fn may_comment(cx: &Cx, frame: &Frame) -> bool {
    cx.access.role >= Role::Member && frame.must_be_active().is_ok()
}

// ---- What was said ----

/// A comment with what it and its answers look like.
struct Said {
    thread: Thread,
    number: Option<i64>,
    /// In the order of `all_of`.
    bodies: Vec<Html>,
}

/// It and its answers.
fn all_of(thread: &Thread) -> impl Iterator<Item = &Comment> {
    std::iter::once(&thread.comment).chain(&thread.replies)
}

/// Where the ids of what is in a list begin: the panel over it may show the same comment.
const LISTED: &str = "listed-";

/// One by one: an unclosed block of code in one must not swallow the links of the next.
async fn draw(
    app: &App,
    cx: &Cx,
    marks: &[Mark],
    threads: Vec<Thread>,
    ids: &'static str,
) -> WebResult<Vec<Said>> {
    let lang = cx.lang;
    let mut said: Vec<Said> = call(app, cx, move |app, actor, ws| {
        let draw = |thread: Thread| {
            let bodies = all_of(&thread).map(|item| {
                let ids = format!("{ids}{}-", item.id);
                render_body(lang, app, actor, ws, &ids, &item.body)
            });
            Ok(Said {
                bodies: bodies.collect::<Result<_>>()?,
                number: None,
                thread,
            })
        };
        threads.into_iter().map(draw).collect()
    })
    .await?;
    for said in &mut said {
        let mark = marks.iter().find(|mark| mark.id == said.thread.comment.id);
        said.number = mark.map(|mark| mark.number);
    }
    Ok(said)
}

fn item<'a>(cx: &Cx, frame: &Frame, said: &'a Said, href: &'a str, ids: &str) -> ThreadItem<'a> {
    let (ws, thread) = (cx.slug(), &said.thread);
    let may_answer = may_comment(cx, frame);
    let entries = all_of(thread).zip(&said.bodies).map(|(item, body)| {
        let own = item.author.kind == "user" && item.author.id == cx.session.user.id;
        let edit =
            (own && may_answer).then(|| format!("{}/edit", thread_url(ws, &frame.id, &item.id)));
        let by = person(ws, &item.author, None);
        let id = format!("{ids}{}", item.id);
        let edited = item.edited_at.is_some();
        comment(
            cx.lang,
            &id,
            &by,
            body.clone(),
            item.created_at,
            edited,
            edit.as_deref(),
        )
    });
    let version = thread.comment.version;
    ThreadItem {
        id: &thread.comment.id,
        number: said.number,
        href,
        pointed: thread.x.is_some(),
        old: (version < frame.version).then(|| OldVersion {
            number: version,
            href: version_url(ws, &frame.id, version),
            current: frame.version,
        }),
        resolved: thread
            .resolved_by
            .as_ref()
            .map(|by| person(ws, by, None))
            .zip(thread.resolved_at),
        said: entries.collect(),
        may_answer,
    }
}

// ---- All of a frame's ----

/// Some of the comments of a frame, and where the next ones are.
struct Listed {
    said: Vec<Said>,
    more: Option<String>,
}

async fn list(
    app: &App,
    cx: &Cx,
    frame: &Frame,
    marks: &[Mark],
    which: Which,
    cursor: Option<String>,
) -> WebResult<Listed> {
    let (state, limit) = match which {
        Which::Open => ("open", OPEN),
        Which::Resolved => ("resolved", RESOLVED),
    };
    let request = PageRequest {
        limit: Some(limit),
        cursor,
    };
    let id = frame.id.clone();
    let Page {
        items, next_cursor, ..
    } = call(app, cx, move |app, actor, ws| {
        comments::list(app, actor, ws, &id, Some(which), &request)
    })
    .await?;
    let more = next_cursor.map(|cursor| {
        let query = serde_urlencoded::to_string([("state", state), ("cursor", &cursor)]);
        format!(
            "{}?{}",
            comments_url(cx.slug(), &frame.id),
            query.unwrap_or_default()
        )
    });
    Ok(Listed {
        said: draw(app, cx, marks, items, LISTED).await?,
        more,
    })
}

fn render_listed(cx: &Cx, frame: &Frame, listed: &Listed, more: &str) -> Html {
    html! {
        @for said in &listed.said {
            @let href = thread_url(cx.slug(), &frame.id, &said.thread.comment.id);
            (listed_thread(cx.lang, &item(cx, frame, said, &href, LISTED)))
        }
        @if let Some(href) = &listed.more { p.older { a href=(href) { (more) } } }
    }
}

/// The open ones, and then those that were resolved.
async fn render_list(app: &App, cx: &Cx, frame: &Frame, marks: &[Mark]) -> WebResult<Html> {
    let lang = cx.lang;
    let open = list(app, cx, frame, marks, Which::Open, None).await?;
    let resolved = list(app, cx, frame, marks, Which::Resolved, None).await?;
    Ok(html! {
        @if open.said.is_empty() { p.muted { (say!(lang, canvas::no_open)) } }
        (render_listed(cx, frame, &open, say!(lang, canvas::more_open)))
        @if !resolved.said.is_empty() {
            details #resolved-comments {
                summary { (say!(lang, canvas::resolved)) }
                (render_listed(cx, frame, &resolved, say!(lang, canvas::more_resolved)))
            }
        }
    })
}

/// The comments of a frame on its page, with the form for one about all of it.
pub(super) async fn section(app: &App, cx: &Cx, frame: &Frame, marks: &[Mark]) -> WebResult<Html> {
    let list = render_list(app, cx, frame, marks).await?;
    let url = format!("{}/list", comments_url(cx.slug(), &frame.id));
    Ok(html! {
        section.frame-comments #comments {
            h2.apart-heading { (say!(cx.lang, canvas::comments)) }
            (cx.live(&url, &["frame"], list))
            (form_or_why(cx, frame, &Form::New(Asked::about(frame.version)), "", None))
        }
    })
}

async fn show_list(
    State(app): State<App>,
    cx: Cx,
    Path((_, id)): Path<(String, String)>,
) -> WebResult<Html> {
    let (frame, marks) = load_frame(&app, &cx, id).await?;
    render_list(&app, &cx, &frame, &marks).await
}

async fn load_frame(app: &App, cx: &Cx, id: String) -> WebResult<(Frame, Vec<Mark>)> {
    call(app, cx, move |app, actor, ws| {
        let frame = frames::get(app, actor, ws, &id, false)?.frame;
        let marks = comments::marks(app, actor, ws, &[&frame.id])?;
        Ok((frame, marks))
    })
    .await
}

// ---- The forms ----

/// What the address of a frame's comments may say: which ones to show, or what a new one is about.
#[derive(Debug, Clone, Default, Deserialize)]
struct Asked {
    state: Option<Which>,
    cursor: Option<String>,
    version: Option<i64>,
    x: Option<f64>,
    y: Option<f64>,
}

impl Asked {
    fn about(version: i64) -> Self {
        Self {
            version: Some(version),
            ..Self::default()
        }
    }
}

/// What is written in one.
enum Form {
    New(Asked),
    /// An answer to the comment with this id, or to the one that it answers.
    Reply(String),
    Edit(String),
}

impl Form {
    /// Where it posts to. The same address shows it.
    fn action(&self, ws: &str, frame: &str) -> String {
        match self {
            Self::New(about) => {
                let all = comments_url(ws, frame);
                let version = about
                    .version
                    .map_or_else(String::new, |it| format!("version={it}"));
                match about.x.zip(about.y) {
                    Some((x, y)) => format!("{all}/at?{version}&x={x}&y={y}"),
                    None => format!("{all}?{version}"),
                }
            }
            Self::Reply(id) => thread_url(ws, frame, id),
            Self::Edit(id) => format!("{}/edit", thread_url(ws, frame, id)),
        }
    }
}

fn blank<'a>(cx: &'a Cx, action: &'a str, reply: bool) -> CommentForm<'a> {
    CommentForm {
        action,
        csrf: &cx.session.csrf,
        author: &cx.session.user.id,
        text: "",
        unsent: false,
        lost_images: false,
        refused: None,
        images: None,
        edited_at: None,
        cancel: None,
        reply,
    }
}

/// The form, or why there is none. One that comes back with its text is there all the same: it is not to be lost.
fn form_or_why(cx: &Cx, frame: &Frame, to: &Form, text: &str, back: Option<Back<'_>>) -> Html {
    let lang = cx.lang;
    if back.is_none() {
        if let Some(why) = takes_none(lang, frame) {
            return html! { p.muted { (why) } };
        }
        if !may_comment(cx, frame) {
            return html! { p.muted { (say!(lang, board::viewers_follow_along_commenting_for)) } };
        }
    }
    let action = to.action(cx.slug(), &frame.id);
    let mut form = blank(cx, &action, matches!(to, Form::Reply(_)));
    form.text = text;
    Back::fill(back, &mut form);
    comment_form(lang, &form)
}

/// The panel for the comments on the frames of a page, and what one is written with, if whoever looks may.
pub(super) fn panel(cx: &Cx, may: bool) -> Html {
    let form = blank(cx, "", false);
    talk(cx.lang, may.then_some(&form))
}

// ---- The pages ----

struct Shown {
    project: ProjectRef,
    page: Html,
}

impl Shown {
    fn new(cx: &Cx, frame: &Frame, title: &str, content: Html) -> Self {
        Self {
            project: frame.project.clone(),
            page: page(cx, frame, title, content),
        }
    }

    fn answer(self, app: &App, cx: &Cx) -> Response {
        cx.answer_in(app, &self.project, self.page)
    }
}

/// The page of all the comments, or of some of them, with the form for another.
async fn all_page(
    app: &App,
    cx: &Cx,
    id: String,
    asked: Asked,
    back: Option<Back<'_>>,
) -> WebResult<Shown> {
    let lang = cx.lang;
    let (frame, marks) = load_frame(app, cx, id).await?;
    let mut steps = way(cx, &frame);
    steps.push((frame.title.clone(), frame_url(cx.slug(), &frame.id)));
    // A place in a list is one among the open ones, unless it says otherwise.
    let which = asked.state.or(asked.cursor.as_ref().map(|_| Which::Open));
    let list = match which {
        None => render_list(app, cx, &frame, &marks).await?,
        Some(which) => {
            let listed = list(app, cx, &frame, &marks, which, asked.cursor.clone()).await?;
            let more = match which {
                Which::Open => say!(lang, canvas::more_open),
                Which::Resolved => say!(lang, canvas::more_resolved),
            };
            render_listed(cx, &frame, &listed, more)
        }
    };
    let title = say!(lang, canvas::comments_on, title = frame.title);
    let content = html! {
        (path_row(cx, &steps, false))
        h1.page-heading { (title) }
        section.frame-comments {
            (list)
            @if let (Some(version), Some(_)) = (asked.version, asked.x) {
                p.muted { (say!(lang, canvas::about_point, number = version)) }
            }
            (form_or_why(cx, &frame, &Form::New(asked), "", back))
        }
    };
    Ok(Shown::new(cx, &frame, &title, content))
}

struct Loaded {
    frame: Frame,
    marks: Vec<Mark>,
    said: Said,
}

async fn load_thread(app: &App, cx: &Cx, frame: String, comment: String) -> WebResult<Loaded> {
    let (frame, marks) = load_frame(app, cx, frame).await?;
    let id = frame.id.clone();
    let found = call(app, cx, move |app, actor, ws| {
        comments::get(app, actor, ws, &id, &comment)
    });
    let said = draw(app, cx, &marks, vec![found.await?], "").await?;
    let said = said.into_iter().next().ok_or(Error::NotFound("comment"))?;
    Ok(Loaded { frame, marks, said })
}

fn render_thread(cx: &Cx, loaded: &Loaded) -> Html {
    let Loaded { frame, said, .. } = loaded;
    let href = thread_url(cx.slug(), &frame.id, &said.thread.comment.id);
    thread(cx.lang, &item(cx, frame, said, &href, ""), &cx.session.csrf)
}

/// A comment with its answers, under its frame.
async fn thread_page(
    app: &App,
    cx: &Cx,
    frame: String,
    comment: String,
    back: Option<Back<'_>>,
) -> WebResult<Shown> {
    let lang = cx.lang;
    let loaded = load_thread(app, cx, frame, comment).await?;
    let Loaded { frame, marks, said } = &loaded;
    let id = &said.thread.comment.id;
    let url = thread_url(cx.slug(), &frame.id, id);
    let followed = cx.live(
        &format!("{url}/thread"),
        &["frame"],
        render_thread(cx, &loaded),
    );
    let form = form_or_why(cx, frame, &Form::Reply(id.clone()), "", back);
    let content = html! {
        (show_frame(cx, frame, marks))
        (thread_view(Some(id), followed, form))
        p.older { a href={ (frame_url(cx.slug(), &frame.id)) "#comments" } { (say!(lang, canvas::all_comments)) } }
    };
    let title = match said.number {
        Some(number) => say!(lang, canvas::comment_number, number = number),
        None => say!(lang, comment::field).into(),
    };
    let title = format!("{title} · {}", frame.title);
    Ok(Shown::new(cx, frame, &title, content))
}

/// Where its author corrects a comment, or an answer.
async fn edit_page(
    app: &App,
    cx: &Cx,
    frame: String,
    id: String,
    back: Option<Back<'_>>,
) -> WebResult<Shown> {
    let lang = cx.lang;
    let loaded = load_thread(app, cx, frame, id.clone()).await?;
    let Loaded { frame, said, .. } = &loaded;
    let found = all_of(&said.thread).find(|comment| comment.id == id);
    let comment = found.ok_or(Error::NotFound("comment"))?;
    if comment.author.kind != "user" || comment.author.id != cx.session.user.id {
        return Err(Error::Forbidden("only its author edits a comment".into()).into());
    }
    let action = Form::Edit(id).action(cx.slug(), &frame.id);
    let thread = &said.thread.comment.id;
    let cancel = format!(
        "{}#comment-{}",
        thread_url(cx.slug(), &frame.id, thread),
        comment.id
    );
    let mut form = CommentForm {
        text: &comment.body,
        edited_at: comment.edited_at,
        cancel: Some(&cancel),
        ..blank(cx, &action, false)
    };
    let title = say!(lang, comment::edit_your_comment);
    let form = match (&back, takes_none(lang, frame)) {
        (None, Some(why)) => html! { p.muted { (why) } },
        _ => {
            Back::fill(back, &mut form);
            comment_form(lang, &form)
        }
    };
    let mut steps = way(cx, frame);
    steps.push((frame.title.clone(), frame_url(cx.slug(), &frame.id)));
    let content = html! {
        (path_row(cx, &steps, false))
        (thread_view(Some(thread), html! { h1.page-heading { (title) } }, form))
    };
    let title = format!("{title} · {}", frame.title);
    Ok(Shown::new(cx, frame, &title, content))
}

async fn page_of(
    app: &App,
    cx: &Cx,
    frame: String,
    form: Form,
    back: Option<Back<'_>>,
) -> WebResult<Shown> {
    match form {
        Form::New(asked) => all_page(app, cx, frame, asked, back).await,
        Form::Reply(comment) => thread_page(app, cx, frame, comment, back).await,
        Form::Edit(comment) => edit_page(app, cx, frame, comment, back).await,
    }
}

type OfFrame = Path<(String, String)>;
type OfComment = Path<(String, String, String)>;

async fn show_all(
    State(app): State<App>,
    cx: Cx,
    Path((_, frame)): OfFrame,
    Query(asked): Query<Asked>,
) -> WebResult<Response> {
    let page = page_of(&app, &cx, frame, Form::New(asked), None).await?;
    Ok(page.answer(&app, &cx))
}

async fn show_one(
    State(app): State<App>,
    cx: Cx,
    Path((_, frame, comment)): OfComment,
) -> WebResult<Response> {
    let page = page_of(&app, &cx, frame, Form::Reply(comment), None).await?;
    Ok(page.answer(&app, &cx))
}

async fn show_thread(
    State(app): State<App>,
    cx: Cx,
    Path((_, frame, comment)): OfComment,
) -> WebResult<Html> {
    let loaded = load_thread(&app, &cx, frame, comment).await?;
    Ok(render_thread(&cx, &loaded))
}

async fn edit(
    State(app): State<App>,
    cx: Cx,
    Path((_, frame, comment)): OfComment,
) -> WebResult<Response> {
    let page = page_of(&app, &cx, frame, Form::Edit(comment), None).await?;
    Ok(page.answer(&app, &cx))
}

/// The page with what somebody wrote in its box, after a login. `path` is what comes after the workspace in the address.
pub async fn resume(
    app: &App,
    cx: &Cx,
    path: &[&str],
    query: &str,
    unsent: &Unsent,
) -> Option<Html> {
    let (frame, form) = match *path {
        [frame, "comments"] | [frame, "comments", "at"] => (
            frame,
            Form::New(serde_urlencoded::from_str(query).unwrap_or_default()),
        ),
        [frame, "comments", id] => (frame, Form::Reply(id.into())),
        [frame, "comments", id, "edit"] => (frame, Form::Edit(id.into())),
        _ => return None,
    };
    let text = lines(&unsent.body);
    let back = Back::Unsent {
        text: &text,
        lost_images: unsent.lost_images.is_some(),
    };
    let shown = page_of(app, cx, frame.into(), form, Some(back)).await;
    shown.ok().map(|shown| shown.page)
}

// ---- Written ----

/// Whether the script asks, which stays on its page: it gets the address of the comment, or why there is none, as JSON.
fn is_script(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .is_some_and(|accept| accept == "application/json")
}

async fn add(
    State(app): State<App>,
    Path((_, frame)): OfFrame,
    Query(asked): Query<Asked>,
    headers: HeaderMap,
    posted: Posted,
) -> WebResult<Response> {
    write(&app, frame, Form::New(asked), is_script(&headers), posted).await
}

async fn answer(
    State(app): State<App>,
    Path((_, frame, comment)): OfComment,
    headers: HeaderMap,
    posted: Posted,
) -> WebResult<Response> {
    write(
        &app,
        frame,
        Form::Reply(comment),
        is_script(&headers),
        posted,
    )
    .await
}

async fn save(
    State(app): State<App>,
    Path((_, frame, comment)): OfComment,
    headers: HeaderMap,
    posted: Posted,
) -> WebResult<Response> {
    write(
        &app,
        frame,
        Form::Edit(comment),
        is_script(&headers),
        posted,
    )
    .await
}

async fn write(
    app: &App,
    frame: String,
    form: Form,
    script: bool,
    Posted {
        cx, body, expired, ..
    }: Posted,
) -> WebResult<Response> {
    if expired {
        if script {
            // It then sends the form as a browser does, and gets the page with the text in it.
            return Ok(StatusCode::UNAUTHORIZED.into_response());
        }
        let back = Back::Unsent {
            text: &body,
            lost_images: false,
        };
        let page = page_of(app, &cx, frame, form, Some(back)).await?;
        return Ok(page.answer(app, &cx));
    }
    let ws = cx.slug().to_owned();
    let action = form.action(&ws, &frame);
    let written = {
        let (id, text) = (frame.clone(), body.clone());
        let new = match &form {
            Form::New(about) => NewComment {
                body: text,
                version: about.version,
                x: about.x,
                y: about.y,
                ..NewComment::default()
            },
            Form::Reply(comment) | Form::Edit(comment) => NewComment {
                body: text,
                reply_to: Some(comment.clone()),
                ..NewComment::default()
            },
        };
        let edits = matches!(form, Form::Edit(_));
        call(app, &cx, move |app, actor, ws| match new.reply_to {
            Some(comment) if edits => {
                let patch = CommentPatch {
                    body: Some(new.body),
                    resolved: None,
                };
                let thread = comments::update(app, actor, ws, &id, &comment, patch)?;
                Ok((thread, Some(comment)))
            }
            _ => Ok((comments::create(app, actor, ws, &id, new)?, None)),
        })
    };
    let error = match written.await {
        Ok((thread, edited)) => {
            // An answer is the last one.
            let last = all_of(&thread).last().map(|comment| comment.id.clone());
            let which = edited.or(last).unwrap_or_default();
            let page = thread_url(&ws, &frame, &thread.comment.id);
            let to = format!("{page}#comment-{which}");
            return Ok(match script {
                true => Json(to).into_response(),
                false => posted(app, &cx, &action, &to),
            });
        }
        Err(WebError::Error(error)) => error,
        Err(other) => return Err(other),
    };
    let about_text = why_refused(cx.lang, &error, &body, false).map(|(why, field)| {
        let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::BAD_REQUEST);
        (status, why, field)
    });
    // A member who may not is no author of what they correct, and no form says that.
    let forbidden = matches!(error, Error::Forbidden(_)) && cx.access.role >= Role::Member;
    let refused = about_text.or_else(|| {
        let (status, why) = why_not(cx.lang, &error).filter(|_| !forbidden)?;
        Some((status, why, None))
    });
    let Some((status, why, field)) = refused else {
        return Err(error.into());
    };
    if script {
        return Ok((status, Json(why)).into_response());
    }
    // Back to the form, with what was written still in it.
    let back = Back::Refused {
        text: &body,
        why: Refused {
            message: why,
            field,
        },
        lost_images: false,
    };
    let page = page_of(app, &cx, frame, form, Some(back)).await?;
    Ok((status, page.page).into_response())
}

#[derive(Deserialize)]
struct Resolved {
    resolved: bool,
}

/// Resolves a comment, or opens it again.
async fn set_state(
    State(app): State<App>,
    cx: Cx,
    Path((_, frame, comment)): OfComment,
    headers: HeaderMap,
    CsrfForm(to): CsrfForm<Resolved>,
) -> WebResult<Response> {
    let patch = CommentPatch {
        resolved: Some(to.resolved),
        body: None,
    };
    let id = frame.clone();
    let done = call(&app, &cx, move |app, actor, ws| {
        comments::update(app, actor, ws, &id, &comment, patch)
    });
    match done.await {
        Ok(thread) => {
            let page = thread_url(cx.slug(), &frame, &thread.comment.id);
            Ok(match is_script(&headers) {
                true => Json(page).into_response(),
                false => Redirect::to(&page).into_response(),
            })
        }
        Err(WebError::Error(error)) if is_script(&headers) => match why_not(cx.lang, &error) {
            Some((status, why)) => Ok((status, Json(why)).into_response()),
            None => Err(error.into()),
        },
        Err(other) => Err(other),
    }
}
