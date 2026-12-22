//! Attached files: serving them, showing them on a card or a page, and taking the images that come
//! with a comment.

use axum::extract::multipart::{Field, Multipart};
use axum::extract::{FromRequest, FromRequestParts, Path, Request, State};
use axum::http::{HeaderMap, Method};
use axum::response::{Redirect, Response};
use axum::{RequestExt, Router, routing::get};
use maud::Html;

use super::{Session, WebError, WebResult, board, wiki};
use crate::files::Reading;
use crate::service::attachments::content::SMALL;
use crate::service::attachments::{self, FileRef, Upload};
use crate::ui::files::{File, file_list};
use crate::{App, Error, Language, files};

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/files/{id}", get(show))
        .route("/w/{ws}/files/{id}/thumbnail", get(thumbnail))
        .route("/w/{ws}/files/{id}/place", get(place))
}

/// Where the files of a workspace are.
pub(super) fn files_url(ws: &str) -> String {
    format!("/w/{ws}/files/")
}

async fn show(
    State(app): State<App>,
    session: Session,
    Path((ws, id)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
) -> WebResult<Response> {
    Ok(files::serve(app, session.actor, ws, id, &method, &headers).await?)
}

async fn thumbnail(
    State(app): State<App>,
    session: Session,
    Path((ws, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> WebResult<Response> {
    Ok(files::serve_thumbnail(&app, session.actor, ws, id, &headers).await?)
}

/// From a file, as the search finds it, to the card or page that it is on.
async fn place(
    State(app): State<App>,
    session: Session,
    Path((ws, id)): Path<(String, String)>,
) -> WebResult<Redirect> {
    let found = {
        let ws = ws.clone();
        app.call(move |app| attachments::get(app, &session.actor, &ws, &id))
            .await?
    };
    let url = match (&found.card, &found.page) {
        (Some(card), _) => board::card_path(&ws, card),
        (None, page) => wiki::page_url(&ws, page.as_deref().unwrap_or_default()),
    };
    Ok(Redirect::to(&format!("{url}#file-{}", found.file.id)))
}

/// The files of a card or a page.
pub(super) fn render(lang: Language, ws: &str, files: &[FileRef]) -> Html {
    let urls: Vec<(String, Option<String>)> = files
        .iter()
        .map(|file| {
            let url = files_url(ws) + &file.id;
            let small = file.is_image() && file.size as u64 <= SMALL;
            let thumbnail = if file.thumbnail {
                Some(format!("{url}/thumbnail"))
            } else {
                small.then(|| url.clone())
            };
            (url, thumbnail)
        })
        .collect();
    let files: Vec<File> = files
        .iter()
        .zip(&urls)
        .map(|(file, (url, thumbnail))| File {
            id: &file.id,
            name: &file.name,
            href: url,
            size: file.size,
            image: file.is_image(),
            thumbnail: thumbnail.as_deref(),
        })
        .collect();
    file_list(lang, &files)
}

/// How many images a comment can bring.
const MOST: usize = 10;

/// The most bytes of a comment and its images. docs/operations.md and the nginx site go by it.
pub(super) fn form_limit(app: &App) -> u64 {
    4 * app.config().max_file
}

/// A posted comment, its CSRF token checked before any image is read. The route must lift axum's own
/// limit on bodies: `read` counts what comes in.
pub(super) struct CommentForm {
    pub body: String,
    pub images: Vec<Upload>,
    /// Until the images are saved.
    pub room: files::Room,
}

impl FromRequest<App> for CommentForm {
    type Rejection = WebError;

    async fn from_request(request: Request, app: &App) -> WebResult<Self> {
        let (mut parts, body) = request.into_parts();
        let Session { actor, csrf, .. } = Session::from_request_parts(&mut parts, app).await?;
        let request = Request::from_parts(parts, body);
        let limit = form_limit(app);
        let declared = files::declared_size(request.headers());
        // The fields around the images take a little too.
        if declared.is_some_and(|size| size > limit + 1024 * 1024) {
            return Err(Error::TooLarge("too much for a comment".into()).into());
        }
        let room = files::reserve(app, &actor, declared.unwrap_or(limit)).await?;
        let reading = Reading::start(declared.unwrap_or(limit));
        let bad = || Error::BadRequest("not the comment form".into());
        let mut form: Multipart = request.extract().await.map_err(|_| bad())?;

        let (mut allowed, mut body, mut images) = (false, String::new(), Vec::new());
        let mut left = limit;
        while let Some(mut field) = reading.next(form.next_field()).await? {
            let name = field.name().unwrap_or_default().to_owned();
            match name.as_str() {
                "csrf" => allowed = read(&reading, &mut field, &mut left).await? == csrf.as_bytes(),
                _ if !allowed => return Err(Error::Forbidden("invalid CSRF token".into()).into()),
                "body" => {
                    let text = read(&reading, &mut field, &mut left).await?;
                    // Browsers send a form's line breaks as CRLF.
                    body = String::from_utf8(text)
                        .map_err(|_| bad())?
                        .replace("\r\n", "\n");
                }
                "images" => {
                    let file = field.file_name().unwrap_or_default().to_owned();
                    let bytes = read(&reading, &mut field, &mut left).await?;
                    // What a browser sends when none was chosen.
                    if bytes.is_empty() {
                        continue;
                    }
                    if bytes.len() as u64 > app.config().max_file {
                        return Err(attachments::too_large(app).into());
                    }
                    if images.len() == MOST {
                        let message = format!("at most {MOST} in a comment");
                        return Err(Error::invalid("images", message).into());
                    }
                    images.push(app.call(move |_| Upload::new(&file, bytes)).await?);
                }
                _ => {}
            }
        }
        if !allowed {
            return Err(Error::Forbidden("invalid CSRF token".into()).into());
        }
        Ok(Self { body, images, room })
    }
}

async fn read(reading: &Reading, field: &mut Field<'_>, left: &mut u64) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    while let Some(piece) = reading.next(field.chunk()).await? {
        *left = left
            .checked_sub(piece.len() as u64)
            .ok_or_else(|| Error::TooLarge("too much for a comment".into()))?;
        bytes.extend_from_slice(&piece);
    }
    Ok(bytes)
}
