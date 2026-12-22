use axum::extract::{Query, State};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::{Cx, WebResult, board, wiki};
use crate::App;
use crate::page::PageRequest;
use crate::service::search::{self, Hit};
use crate::ui::empty_state;
use crate::ui::search::{search_form, search_result};
use crate::ui::shell::{Nav, page_header};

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
    let content = html! {
        (page_header("Buscar", false))
        (search_form(&cx.path("search"), &q))
        @if q.trim().is_empty() {
            (empty_state("O que você procura?", html! { "A busca cobre tudo neste workspace." }))
        } @else if found.items.is_empty() {
            (empty_state("Nada encontrado", html! { "Nenhum resultado para “" (q) "”." }))
        } @else {
            ol.results { @for hit in &found.items { (result(cx.slug(), hit)) } }
            @if let Some(cursor) = &found.next_cursor {
                @let query = serde_urlencoded::to_string([("q", &q), ("cursor", cursor)]);
                p { a href={ (cx.path("search")) "?" (query.unwrap_or_default()) } { "Mais resultados" } }
            }
        }
    };
    Ok(cx.page("Buscar", Nav::Search, content))
}

/// Each module says what its kind is called and where it opens.
fn result(ws: &str, hit: &Hit) -> Html {
    let (kind, href) = board::link(ws, &hit.kind, &hit.id)
        .or_else(|| wiki::link(ws, &hit.kind, &hit.id))
        .unwrap_or_else(|| match hit.kind.as_str() {
            "agent" => ("agente", format!("/w/{ws}/activity?actor={}", hit.id)),
            _ => ("item", format!("/w/{ws}/activity?subject_id={}", hit.id)),
        });
    search_result(Some(&href), &hit.title, kind, &hit.snippet, hit.updated_at)
}
