use axum::extract::{Query, State};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::{Cx, WebResult, board, wiki};
use crate::page::PageRequest;
use crate::service::search::{self, Hit};
use crate::ui::empty_state;
use crate::ui::search::{search_form, search_result};
use crate::ui::shell::{Nav, page_header};
use crate::{App, Language};

pub fn router() -> Router<App> {
    Router::new().route("/w/{ws}/search", get(show))
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    q: String,
}

async fn show(
    State(app): State<App>,
    cx: Cx,
    Query(Search { q }): Query<Search>,
    Query(page): Query<PageRequest>,
) -> WebResult<Html> {
    let (actor, slug, query) = (cx.session.actor.clone(), cx.slug().to_owned(), q.clone());
    let found = app
        .call(move |app| search::search(app, &actor, &slug, &query, None, &page))
        .await?;
    let lang = cx.lang;
    let title = lang.pick("Search", "Buscar");
    let content = html! {
        (page_header(lang, title, false))
        (search_form(lang, &cx.path("search"), &q))
        @if q.trim().is_empty() {
            (empty_state(
                lang.pick("What are you looking for?", "O que você procura?"),
                html! {
                    (lang.pick(
                        "Search covers everything in this workspace.",
                        "A busca cobre tudo neste workspace.",
                    ))
                },
            ))
        } @else if found.items.is_empty() {
            (empty_state(
                lang.pick("Nothing found", "Nada encontrado"),
                lang.pick(
                    html! { "Nothing has all the words of “" (q) "”. Try fewer words, or just the start of one." },
                    html! { "Nada tem todas as palavras de “" (q) "”. Tente menos palavras, ou só o começo de uma." },
                ),
            ))
        } @else {
            ol.results { @for hit in &found.items { (result(lang, cx.slug(), hit)) } }
            @if let Some(cursor) = &found.next_cursor {
                @let query = serde_urlencoded::to_string([("q", &q), ("cursor", cursor)]);
                p { a href={ (cx.path("search")) "?" (query.unwrap_or_default()) } { (lang.pick("More results", "Mais resultados")) } }
            }
        }
    };
    Ok(cx.page(title, Nav::Search, content))
}

/// Each module says what its kind is called and where it opens.
fn result(lang: Language, ws: &str, hit: &Hit) -> Html {
    let (kind, href) = board::link(lang, ws, &hit.kind, &hit.id)
        .or_else(|| wiki::link(lang, ws, &hit.kind, &hit.id))
        .unwrap_or_else(|| match hit.kind.as_str() {
            "attachment" => (
                lang.pick("file", "arquivo"),
                format!("/w/{ws}/files/{}/place", hit.id),
            ),
            "agent" => (
                lang.pick("agent", "agente"),
                format!("/w/{ws}/activity?actor={}", hit.id),
            ),
            _ => (
                lang.pick("item", "item"),
                format!("/w/{ws}/activity?subject_id={}", hit.id),
            ),
        });
    search_result(
        lang,
        Some(&href),
        &hit.title,
        kind,
        &hit.snippet,
        hit.updated_at,
    )
}
