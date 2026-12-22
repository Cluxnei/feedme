//! Correcting a comment, and never losing one. A comment that is posted when the session has ended goes
//! through the login page, inside its form, and comes back in its box: never in an address or a log.

use axum::extract::{FromRequest, FromRequestParts, Path, RawForm, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Router, routing::get};
use axum_extra::extract::CookieJar;
use maud::{Html, html};
use serde::Deserialize;

use super::board::{card_page, card_path};
use super::session::{COOKIE, parse_form};
use super::{Cx, Session, WebError, WebResult, login};
use crate::service::board::comments;
use crate::ui::comment::{CommentForm, comment_form};
use crate::ui::shell::{Nav, page_header};
use crate::{App, Error, Language};

pub fn router() -> Router<App> {
    Router::new().route(
        "/w/{ws}/cards/{card}/comments/{comment}/edit",
        get(show).post(save),
    )
}

pub(super) fn edit_path(ws: &str, card: &str, comment: &str) -> String {
    format!("{}/comments/{comment}/edit", card_path(ws, card))
}

/// A comment that could not be taken when it was posted.
#[derive(Deserialize)]
pub(super) struct Unsent {
    /// The id of who wrote it. Whoever else logs in does not get it, nor anyone if it is missing, as in
    /// a page from before an upgrade.
    #[serde(default)]
    pub author: String,
    pub body: String,
}

/// Browsers send a form's line breaks as CRLF.
fn lines(sent: &str) -> String {
    sent.replace("\r\n", "\n")
}

/// Whether the browser says that one of our pages sent this. Without a session there is no token to go
/// by, and another site must not put words in someone's box. (`web::same_origin` lets through the
/// browsers that say nothing, as they do over plain HTTP.)
pub(super) fn is_ours(headers: &HeaderMap) -> bool {
    headers
        .get("sec-fetch-site")
        .is_some_and(|site| site == "same-origin")
}

/// A comment posted by `ui::comment_form`, its CSRF token checked. Without a session, the answer is the
/// login page, which takes the text along.
pub(super) struct Posted {
    pub cx: Cx,
    pub body: String,
    /// The form is from an earlier session of the same person: show it again, with the text.
    pub expired: bool,
}

impl FromRequest<App> for Posted {
    type Rejection = Response;

    async fn from_request(request: Request, app: &App) -> Result<Self, Response> {
        let refuse = |error: Error| WebError::from(error).into_response();
        let (mut parts, body) = request.into_parts();
        let cx = Cx::from_request_parts(&mut parts, app).await;
        let Ok(lang) = Language::from_request_parts(&mut parts, app).await;
        let jar = CookieJar::from_headers(&parts.headers);
        let ours = is_ours(&parts.headers);
        let RawForm(form) = RawForm::from_request(Request::from_parts(parts, body), app)
            .await
            .map_err(|rejection| refuse(Error::BadRequest(rejection.body_text())))?;
        let unsent = || {
            let sent = ours.then(|| serde_urlencoded::from_bytes::<Unsent>(&form).ok());
            sent.flatten().filter(|sent| !sent.author.is_empty())
        };
        let (cx, text, expired) = match cx {
            Ok(cx) => {
                let cookie = jar.get(COOKIE).map_or("", |cookie| cookie.value());
                match parse_form::<Unsent>(&form, cookie) {
                    Ok(sent) => (cx, sent.body, false),
                    Err(error @ Error::Forbidden(_)) => match unsent() {
                        Some(sent) if sent.author == cx.session.user.id => (cx, sent.body, true),
                        _ => return Err(refuse(error)),
                    },
                    Err(error) => return Err(refuse(error)),
                }
            }
            Err(WebError::Login(next)) => {
                let Some(sent) = unsent() else {
                    return Err(WebError::Login(next).into_response());
                };
                let form = login::fresh_form(lang, app, jar, "", &next, None, Some(&sent));
                return Err(match form {
                    Ok(form) => (StatusCode::UNAUTHORIZED, form).into_response(),
                    Err(error) => error.into_response(),
                });
            }
            Err(error) => return Err(error.into_response()),
        };
        Ok(Self {
            cx,
            body: lines(&text),
            expired,
        })
    }
}

/// The page at `next` with the comment in its box, for who just logged in with `secret`. None if it is
/// not theirs, or cannot be posted there any more.
pub(super) async fn resume(
    app: &App,
    lang: Language,
    secret: String,
    next: &str,
    unsent: &Unsent,
) -> Option<Html> {
    let session = Session::open(app, secret, None).await.ok()?;
    if session.user.id != unsent.author {
        return None;
    }
    let path: Vec<&str> = next.split('/').skip(1).collect();
    let (ws, card, comment) = match path[..] {
        ["w", ws, "cards", card] => (ws, card, None),
        ["w", ws, "cards", card, "comments", id, "edit"] => (ws, card, Some(id)),
        _ => return None,
    };
    let cx = Cx::open(app, lang, session, ws.into(), next.into()).await;
    let cx = cx.ok()?;
    let body = lines(&unsent.body);
    let body = Some(&*body);
    let page = match comment {
        None => card_page(app, &cx, card, None, body).await,
        Some(id) => edit_page(app, &cx, card, id, body).await,
    };
    page.ok()
}

async fn edit_page(
    app: &App,
    cx: &Cx,
    card: &str,
    comment: &str,
    unsent: Option<&str>,
) -> WebResult<Html> {
    let lang = cx.lang;
    let found = {
        let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
        let (card, comment) = (card.to_owned(), comment.to_owned());
        app.call(move |app| comments::get_own(app, &actor, &slug, &card, &comment))
    };
    let (card, comment) = found.await?;
    let path = card_path(cx.slug(), &card.key);
    let title = lang.pick("Edit your comment", "Editar seu comentário");
    let content = html! {
        (page_header(lang, title, false))
        p { a href=(path) { (card.key) " " (card.title) } }
        (comment_form(lang, &CommentForm {
            action: &edit_path(cx.slug(), &card.key, &comment.id),
            csrf: &cx.session.csrf,
            author: &cx.session.user.id,
            text: unsent.unwrap_or(&comment.body),
            unsent: unsent.is_some(),
            edited_at: comment.edited_at,
            cancel: Some(&format!("{path}#comment-{}", comment.id)),
        }))
    };
    Ok(cx.page(&format!("{title} · {}", card.key), Nav::Board, content))
}

type At = Path<(String, String, String)>;

async fn show(State(app): State<App>, cx: Cx, Path((_, card, comment)): At) -> WebResult<Html> {
    edit_page(&app, &cx, &card, &comment, None).await
}

async fn save(
    State(app): State<App>,
    Path((_, card, comment)): At,
    Posted { cx, body, expired }: Posted,
) -> WebResult<Response> {
    if expired {
        let page = edit_page(&app, &cx, &card, &comment, Some(&body)).await?;
        return Ok(page.into_response());
    }
    let to = format!("{}#comment-{comment}", card_path(cx.slug(), &card));
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    app.call(move |app| comments::edit(app, &actor, &slug, &card, &comment, body))
        .await?;
    Ok(Redirect::to(&to).into_response())
}
