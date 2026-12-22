//! Attached files: serving them, and showing them on a card or a page. The images that come with a
//! comment are taken by `web::comments`.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method};
use axum::response::{Redirect, Response};
use axum::{Router, routing::get};
use maud::Html;

use super::{Session, WebResult, board, wiki};
use crate::service::attachments::content::SMALL;
use crate::service::attachments::{self, FileRef};
use crate::ui::files::{File, file_list};
use crate::{App, Language, files};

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
