//! What surrounds a page of the wiki: where it is, who wrote it, its versions.

use maud::{Html, html};

use super::{Author, Sample, Who, relative_time, tag};
use crate::Language;
use crate::time::Timestamp;

/// The way to a page, as (title, address), without the page itself.
pub fn breadcrumb(lang: Language, steps: &[(&str, String)]) -> Html {
    html! {
        nav.crumbs aria-label=(lang.pick("Path", "Caminho")) {
            ol { @for (title, href) in steps { li { a href=(href) { (title) } } } }
        }
    }
}

/// Who did something to a page, and when. `what` continues the sentence.
pub fn byline(lang: Language, by: &Author, what: Html, at: Timestamp) -> Html {
    html! {
        span.byline { (by.avatar(lang)) span { (by.name()) " " (what) } (relative_time(lang, at)) }
    }
}

pub struct PageItem<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub href: &'a str,
    pub labels: &'a [String],
    /// Who changed it last, and when.
    pub by: Author<'a>,
    pub at: Timestamp,
}

pub fn page_list(lang: Language, items: &[PageItem]) -> Html {
    html! {
        ul.page-list {
            @for item in items {
                li id={ "page-" (item.id) } {
                    div.row {
                        a href=(item.href) { (item.title) }
                        @for label in item.labels { (tag(label)) }
                    }
                    (byline(lang, &item.by, html! {}, item.at))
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
    pub by: Author<'a>,
    pub at: Timestamp,
}

pub fn version_list(lang: Language, items: &[VersionItem]) -> Html {
    html! {
        ol.version-list {
            @for item in items {
                li id={ "version-" (item.number) } {
                    div.row {
                        a href=(item.href) { (lang.pick("Version ", "Versão ")) (item.number) }
                        @if item.since.is_none() { (tag(lang.pick("current", "atual"))) }
                        span.what { (item.what) }
                    }
                    div.row {
                        (byline(lang, &item.by, html! {}, item.at))
                        span.compare {
                            @if let Some(href) = item.diff { a href=(href) { (lang.pick("What changed", "O que mudou")) } }
                            @if let Some(href) = item.since { a href=(href) { (lang.pick("Compare with the current one", "Comparar com a atual")) } }
                        }
                    }
                }
            }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let labels = [
        "api".to_owned(),
        lang.pick("report", "relatório").to_owned(),
    ];
    let by = |who| Author {
        who,
        href: Some("#".into()),
    };
    vec![
        (
            lang.pick("Path and authors", "Caminho e autoria"),
            html! {
                (breadcrumb(lang, &[("Wiki", "#".into()), (lang.pick("Architecture", "Arquitetura"), "#".into())]))
                div.row {
                    (byline(lang, &by(Who::Agent("codex-api")), html! { (lang.pick("created", "criou")) }, ago(3000)))
                    (byline(lang, &by(Who::Human("Ana Lima")), html! { (lang.pick("edited", "mudou")) }, ago(5)))
                }
            },
        ),
        (
            lang.pick("List of pages", "Lista de páginas"),
            page_list(
                lang,
                &[
                    PageItem {
                        id: "a",
                        title: lang.pick("Load report", "Relatório de carga"),
                        href: "#",
                        labels: &labels,
                        by: by(Who::Agent("codex-api")),
                        at: ago(12),
                    },
                    PageItem {
                        id: "b",
                        title: lang.pick("Loose ideas", "Ideias soltas"),
                        href: "#",
                        labels: &[],
                        by: by(Who::Human("Ana Lima")),
                        at: ago(1600),
                    },
                ],
            ),
        ),
        (
            lang.pick("Versions", "Versões"),
            version_list(
                lang,
                &[
                    VersionItem {
                        number: 2,
                        href: "#",
                        diff: Some("#"),
                        since: None,
                        what: html! { (lang.pick("Explains the reconnection", "Explica a reconexão")) },
                        by: by(Who::Agent("codex-api")),
                        at: ago(12),
                    },
                    VersionItem {
                        number: 1,
                        href: "#",
                        diff: None,
                        since: Some("#"),
                        what: html! {},
                        by: by(Who::Human("Ana Lima")),
                        at: ago(1600),
                    },
                ],
            ),
        ),
    ]
}
