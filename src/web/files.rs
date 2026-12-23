//! Attached files: serving them, and showing them on a card or a page. The images that come with a
//! comment are taken by `web::comments`.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method};
use axum::response::{Redirect, Response};
use axum::{Router, routing::get};
use maud::{Html, html};

use super::activity::path_of;
use super::{Cx, Session, WebResult, board, wiki};
use crate::service::attachments::content::SMALL;
use crate::service::attachments::rules::offered_name;
use crate::service::attachments::{self, FileRef, Withheld, kinds};
use crate::ui::files::{
    File, file_list, file_size, mark_advice, mark_words, type_words, withheld_words,
};
use crate::ui::shell::{Nav, page_header};
use crate::ui::{Author, Who, relative_time, tag};
use crate::{App, Error, Language, files};

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/files/{id}", get(show))
        .route("/w/{ws}/files/{id}/thumbnail", get(thumbnail))
        .route("/w/{ws}/files/{id}/place", get(place))
        .route("/w/{ws}/files/{id}/about", get(about))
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

/// Where a file opens for people. What a browser shows by itself, or what is only text, right away; for
/// anything else, and whatever has a mark, the page that says what it is first.
pub(super) fn file_href(ws: &str, file: &FileRef) -> String {
    let url = files_url(ws) + &file.id;
    if is_plain(file) { url } else { url + "/about" }
}

fn is_plain(file: &FileRef) -> bool {
    let known = file.is_image() || kinds::is_text(&file.kind) || file.kind == "application/pdf";
    known && file.marks.is_empty() && file.withheld.is_none()
}

/// What a file is, how large and who attached it, before it is downloaded.
async fn about(
    State(app): State<App>,
    cx: Cx,
    Path((ws, id)): Path<(String, String)>,
) -> WebResult<Html> {
    let lang = cx.lang;
    let has_scanner = app.scanner().is_some();
    let found = {
        let (actor, ws) = (cx.session.actor.clone(), ws.clone());
        app.call(move |app| attachments::get(app, &actor, &ws, &id))
            .await?
    };
    let file = &found.file;
    let withheld = file
        .withheld
        .filter(|why| *why != Withheld::Waiting || has_scanner);
    let offered = offered_name(&file.name);
    let by = &found.author;
    let author = Author {
        who: if by.kind == "agent" {
            Who::Agent(&by.name)
        } else {
            Who::Human(&by.name)
        },
        href: Some(path_of(&ws, &by.id)),
    };
    let (nav, place, from) = match (&found.card, &found.page) {
        (Some(card), _) => (Nav::Board, board::card_path(&ws, card), ("card", card)),
        (None, page) => {
            let page = page.as_ref().ok_or(Error::NotFound("page"))?;
            (Nav::Wiki, wiki::page_url(&ws, page), ("page", page))
        }
    };
    let report = serde_urlencoded::to_string([from]).unwrap_or_default();
    let content = html! {
        (page_header(lang, &file.name, false))
        section.panel {
            div.facts {
                span.muted { (lang.pick("What it is", "O que é")) }
                span { (type_words(lang, &file.kind)) " " code.muted { (file.kind) } }
                span.muted { (lang.pick("Size", "Tamanho")) }
                span { (file_size(lang, file.size)) }
                span.muted { (lang.pick("Attached by", "Anexado por")) }
                span.row { (author.avatar(lang)) (author.name()) (relative_time(lang, found.created_at)) }
                span.muted { (lang.pick("Attached to", "Anexado a")) }
                span { a href=(place) { (from.1) } }
                span.muted { "SHA-256" }
                code { (found.sha256) }
            }
            @if !file.marks.is_empty() || withheld.is_some() {
                ul.marks {
                    @if let Some(why) = withheld {
                        @let (words, advice) = withheld_words(lang, why);
                        li { (tag(words)) " " (advice) }
                    }
                    @for mark in &file.marks {
                        li { (tag(mark_words(lang, mark))) " " (mark_advice(lang, mark)) }
                    }
                }
            }
            @if withheld.is_none() {
                p.hint { (lang.pick(
                    "Only open it if you expected it from who attached it: no check finds everything.",
                    "Só abra se você esperava isso de quem anexou: nenhuma verificação encontra tudo.",
                )) }
                @if offered != file.name {
                    p.hint { (lang.pick(
                        html! { "It is saved as " code { (offered) } ", so that it opens as text and does not run." },
                        html! { "Ele é salvo como " code { (offered) } ", para abrir como texto e não ser executado." },
                    )) }
                }
                p.download { a.button href={ (files_url(&ws)) (file.id) } download { (lang.pick("Download", "Baixar")) } }
            }
            p.hint { a href={ (cx.path("report")) "?" (report) } { (lang.pick("Report abuse", "Denunciar abuso")) } }
        }
    };
    Ok(cx.page(&file.name, nav, content))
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
            let href = file_href(ws, file);
            let small = file.is_image() && file.size as u64 <= SMALL;
            let thumbnail = if file.withheld.is_some() {
                None
            } else if file.thumbnail {
                Some(format!("{url}/thumbnail"))
            } else {
                small.then(|| url.clone())
            };
            (href, thumbnail)
        })
        .collect();
    let files: Vec<File> = files
        .iter()
        .zip(&urls)
        .map(|(file, (url, thumbnail))| File {
            id: &file.id,
            name: &file.name,
            href: url,
            about: !is_plain(file),
            size: file.size,
            kind: type_words(lang, &file.kind),
            mark: match file.withheld {
                Some(why) => Some(withheld_words(lang, why).0),
                // The worst is the first.
                None => file.marks.first().map(|mark| mark_words(lang, mark)),
            },
            image: file.is_image() && is_plain(file),
            thumbnail: thumbnail.as_deref(),
        })
        .collect();
    file_list(lang, &files)
}
