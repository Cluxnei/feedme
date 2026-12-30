use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::{Cx, View, WebResult, board, canvas, wiki};
use crate::page::PageRequest;
use crate::service::board::mentions::{self, InColumn};
use crate::service::search::{self, Hit, Narrow};
use crate::texts::{say, say_html};
use crate::ui::brand::{State as Symbol, symbol};
use crate::ui::projects::{of_project, project_tabs};
use crate::ui::search::{SearchResult, search_form, search_result};
use crate::ui::shell::{Nav, page_header};
use crate::ui::{empty_state, in_column};
use crate::{App, Language, Result};

pub fn router() -> Router<App> {
    Router::new().route("/w/{ws}/search", get(show))
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    q: String,
    /// Only what is of this one: `card`, `page`, `attachment`.
    kind: Option<String>,
    /// Only what is in this one, by its slug or id.
    project: Option<String>,
}

impl Search {
    /// The address of the results, from `cursor` on.
    fn url(
        &self,
        cx: &Cx,
        (kind, project): (Option<&str>, Option<&str>),
        cursor: Option<&str>,
    ) -> String {
        let query = [
            ("q", Some(self.q.as_str())),
            ("kind", kind),
            ("project", project),
            ("cursor", cursor),
        ];
        let query: Vec<_> = query
            .into_iter()
            .filter_map(|(name, value)| Some((name, value?)))
            .collect();
        let query = serde_urlencoded::to_string(query).unwrap_or_default();
        format!("{}?{query}", cx.path("search"))
    }
}

async fn show(
    State(app): State<App>,
    cx: Cx,
    Query(search): Query<Search>,
    Query(page): Query<PageRequest>,
) -> WebResult<Html> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let project = match &search.project {
        Some(project) => Some(cx.project(project)?),
        None => None,
    };
    let (query, only) = (search.q.clone(), search.kind.clone());
    let within = project.map(|project| project.id.clone());
    let (found, places) = app
        .call(move |app| -> Result<_> {
            let narrow = Narrow {
                kind: only.as_deref(),
                project: within.as_deref(),
            };
            let found = search::search(app, &actor, &slug, &query, narrow, &page)?;
            let cards = found.items.iter().filter(|hit| hit.kind == "card");
            let cards: Vec<&str> = cards.map(|hit| hit.id.as_str()).collect();
            let places = mentions::places(app, &actor, &slug, &cards)?;
            Ok((found, places))
        })
        .await?;
    let lang = cx.lang;
    let title = say!(lang, search::search);
    let (q, only) = (search.q.trim(), search.kind.as_deref());
    let kinds = [
        (None, say!(lang, search::all)),
        (Some("card"), say!(lang, search::cards)),
        (Some("page"), say!(lang, search::pages)),
        (Some("attachment"), say!(lang, search::files)),
    ];
    let within = search.project.as_deref();
    let of = |project: Option<&str>| search.url(&cx, (only, project), None);
    let tabs = html! {
        @if cx.has_several() { (project_tabs(lang, cx.projects(), project, &of)) }
    };
    let content = html! {
        (page_header(lang, title, false))
        (search_form(lang, &cx.path("search"), &search.q, &[("kind", only), ("project", within)]))
        (tabs)
        @if q.is_empty() {
            div.sheet {
                (empty_state(
                    say!(lang, search::what_you_looking_for),
                    html! {
                        (say!(lang, search::search_covers_everything_in_this)) " "
                        (say!(lang, search::how_to_search))
                    },
                ))
            }
        } @else {
            nav.tabs aria-label=(say!(lang, search::kinds)) {
                @for (kind, name) in kinds {
                    a href=(search.url(&cx, (kind, within), None)) aria-current=[(kind == only).then_some("page")] { (name) }
                }
            }
            @if found.items.is_empty() {
                div.sheet.blank {
                    (symbol(Symbol::Idle))
                    (empty_state(
                        say!(lang, search::nothing_found),
                        say_html!(lang, search::nothing_has_all_words, q = q),
                    ))
                }
            } @else {
                ol.results { @for hit in &found.items { (result(lang, cx.slug(), hit, &places)) } }
                @if let Some(cursor) = &found.next_cursor {
                    p.older { a href=(search.url(&cx, (only, within), Some(cursor))) { (say!(lang, search::more_results)) } }
                }
            }
        }
    };
    let view = View {
        project,
        filter: Some(&of),
        ..View::new(title, Nav::Search)
    };
    Ok(cx.show(&view, content))
}

/// Each module says what its kind is called and where it opens. A card says more: its key, and its column.
fn result(lang: Language, ws: &str, hit: &Hit, places: &HashMap<String, InColumn>) -> Html {
    let (kind, href) = board::link(lang, ws, &hit.kind, &hit.id)
        .or_else(|| wiki::link(lang, ws, &hit.kind, &hit.id))
        .or_else(|| canvas::link(lang, ws, &hit.kind, &hit.id))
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
    let icon = match hit.kind.as_str() {
        "card" => Nav::Board,
        "agent" => Nav::Agents,
        "page" => Nav::Wiki,
        _ => Nav::Activity,
    };
    let href = match &hit.comment {
        Some(comment) if hit.kind == "frame" => canvas::comment_url(ws, &hit.id, comment),
        // An old one is not on the card's first page, which opens all the same.
        Some(comment) => format!("{href}#comment-{comment}"),
        None => href,
    };
    let about = html! {
        @if let Some(place) = places.get(&hit.id) {
            // Its icon, its key and its column say it to who sees them.
            span.unseen { (kind) }
            span.key { (place.key) }
            (in_column(&place.column, Some(place.kind)))
        } @else {
            span { (kind) }
        }
        @if let Some(project) = hit.project.as_ref().filter(|project| !project.alone) {
            (of_project(lang, &project.name))
        }
        @if hit.comment.is_some() { span { (say!(lang, search::in_a_comment)) } }
    };
    let result = SearchResult {
        href: &href,
        title: &hit.heading,
        icon,
        about,
        snippet: &hit.snippet,
        at: hit.updated_at,
    };
    search_result(lang, &result)
}
