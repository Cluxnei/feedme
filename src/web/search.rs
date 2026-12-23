use axum::extract::{Query, State};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::{Cx, WebResult, board, wiki};
use crate::page::PageRequest;
use crate::service::search::{self, Hit};
use crate::texts::{say, say_html};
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
    let title = say!(lang, search::search);
    let content = html! {
        (page_header(lang, title, false))
        (search_form(lang, &cx.path("search"), &q))
        @if q.trim().is_empty() {
            (empty_state(
                say!(lang, search::what_you_looking_for),
                html! {
                    (say!(lang, search::search_covers_everything_in_this))
                },
            ))
        } @else if found.items.is_empty() {
            (empty_state(
                say!(lang, search::nothing_found),
                say_html!(lang, search::nothing_has_all_words, q = q),
            ))
        } @else {
            ol.results { @for hit in &found.items { (result(lang, cx.slug(), hit)) } }
            @if let Some(cursor) = &found.next_cursor {
                @let query = serde_urlencoded::to_string([("q", &q), ("cursor", cursor)]);
                p { a href={ (cx.path("search")) "?" (query.unwrap_or_default()) } { (say!(lang, search::more_results)) } }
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
                say!(lang, search::found_file),
                format!("/w/{ws}/files/{}/place", hit.id),
            ),
            "agent" => (
                say!(lang, search::found_agent),
                format!("/w/{ws}/activity?actor={}", hit.id),
            ),
            _ => (
                say!(lang, search::found_item),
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
