//! What surrounds a page of the wiki: where it is, who wrote it, its versions.

use maud::{Html, html};

use super::{Sample, Who, avatar, relative_time, tag};
use crate::time::Timestamp;

/// The way to a page, as (title, address), without the page itself.
pub fn breadcrumb(steps: &[(&str, String)]) -> Html {
    html! {
        nav.crumbs aria-label="Caminho" {
            ol { @for (title, href) in steps { li { a href=(href) { (title) } } } }
        }
    }
}

/// Who did something to a page, and when. `what` continues the sentence.
pub fn byline(who: Who, what: Html, at: Timestamp) -> Html {
    html! {
        span.byline { (avatar(who)) span { (who.name()) " " (what) } (relative_time(at)) }
    }
}

pub struct PageItem<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub href: &'a str,
    pub labels: &'a [String],
    /// Who changed it last, and when.
    pub who: Who<'a>,
    pub at: Timestamp,
}

pub fn page_list(items: &[PageItem]) -> Html {
    html! {
        ul.page-list {
            @for item in items {
                li id={ "page-" (item.id) } {
                    div.row {
                        a href=(item.href) { (item.title) }
                        @for label in item.labels { (tag(label)) }
                    }
                    (byline(item.who, html! {}, item.at))
                }
            }
        }
    }
}

pub struct VersionItem<'a> {
    pub number: i64,
    pub href: &'a str,
    /// What it changed. None for the first version.
    pub diff: Option<&'a str>,
    /// Everything that changed since. None for the current version.
    pub since: Option<&'a str>,
    pub what: Html,
    pub who: Who<'a>,
    pub at: Timestamp,
}

pub fn version_list(items: &[VersionItem]) -> Html {
    html! {
        ol.version-list {
            @for item in items {
                li id={ "version-" (item.number) } {
                    div.row {
                        a href=(item.href) { "Versão " (item.number) }
                        @if item.since.is_none() { (tag("atual")) }
                        span.what { (item.what) }
                    }
                    div.row {
                        (byline(item.who, html! {}, item.at))
                        span.compare {
                            @if let Some(href) = item.diff { a href=(href) { "O que mudou" } }
                            @if let Some(href) = item.since { a href=(href) { "Comparar com a atual" } }
                        }
                    }
                }
            }
        }
    }
}

pub fn samples() -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let labels = ["api".to_owned(), "relatório".to_owned()];
    vec![
        (
            "Caminho e autoria",
            html! {
                (breadcrumb(&[("Wiki", "#".into()), ("Arquitetura", "#".into())]))
                div.row {
                    (byline(Who::Agent("codex-api"), html! { "criou" }, ago(3000)))
                    (byline(Who::Human("Ana Lima"), html! { "mudou" }, ago(5)))
                }
            },
        ),
        (
            "Lista de páginas",
            page_list(&[
                PageItem {
                    id: "a",
                    title: "Relatório de carga",
                    href: "#",
                    labels: &labels,
                    who: Who::Agent("codex-api"),
                    at: ago(12),
                },
                PageItem {
                    id: "b",
                    title: "Ideias soltas",
                    href: "#",
                    labels: &[],
                    who: Who::Human("Ana Lima"),
                    at: ago(1600),
                },
            ]),
        ),
        (
            "Versões",
            version_list(&[
                VersionItem {
                    number: 2,
                    href: "#",
                    diff: Some("#"),
                    since: None,
                    what: html! { "Explica a reconexão" },
                    who: Who::Agent("codex-api"),
                    at: ago(12),
                },
                VersionItem {
                    number: 1,
                    href: "#",
                    diff: None,
                    since: Some("#"),
                    what: html! {},
                    who: Who::Human("Ana Lima"),
                    at: ago(1600),
                },
            ]),
        ),
    ]
}
