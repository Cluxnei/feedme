//! What surrounds a page of the wiki: where it is, who wrote it, its versions.

use maud::{Html, html};

use super::{Author, Sample, Who, label, relative_time, tag};
use crate::Language;
use crate::texts::say;
use crate::time::Timestamp;

/// The way to a page, as (title, address), without the page itself.
pub fn breadcrumb(lang: Language, steps: &[(&str, String)]) -> Html {
    html! {
        nav.crumbs aria-label=(say!(lang, wiki::path)) {
            ol { @for (title, href) in steps { li { a href=(href) { (title) } } } }
        }
    }
}

/// Who did something to a page, and when. `what` continues the sentence.
pub fn byline(lang: Language, by: &Author, what: Html, at: Timestamp) -> Html {
    html! {
        span.byline { (by.avatar(lang)) span { strong { (by.name()) } " " (what) " " (relative_time(lang, at)) } }
    }
}

/// The sections of a text: their level, title and anchor. Nothing if it has fewer than two.
pub fn contents<'a>(
    lang: Language,
    headings: impl Iterator<Item = (u8, &'a str, &'a str)>,
) -> Html {
    let shown: Vec<_> = headings.filter(|(level, ..)| *level <= 3).collect();
    let top = shown.iter().map(|(level, ..)| *level).min();
    let title = say!(lang, wiki::on_this_page);
    html! {
        @if shown.len() > 1 {
            nav.toc aria-label=(title) {
                h2 { (title) }
                // Without an id: live.js would take what is always on the screen for what is being read.
                ol {
                    @for (level, heading, anchor) in shown {
                        li.deeper[Some(level) != top] { a href={ "#" (anchor) } { (heading) } }
                    }
                }
            }
        }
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
        ul.page-list.items {
            @for item in items {
                li id={ "page-" (item.id) } {
                    div.row {
                        a href=(item.href) { (item.title) }
                        @for text in item.labels { (label(text)) }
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
    pub current: bool,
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
        ol.version-list.items {
            @for item in items {
                li id={ "version-" (item.number) } {
                    div.row {
                        a href=(item.href) { (say!(lang, wiki::version, number = item.number)) }
                        @if item.current { (tag(say!(lang, wiki::current))) }
                        span.what { (item.what) }
                    }
                    div.row {
                        (byline(lang, &item.by, html! {}, item.at))
                        span.compare {
                            @if let Some(href) = item.diff { a href=(href) { (say!(lang, wiki::what_changed)) } }
                            @if let Some(href) = item.since { a href=(href) { (say!(lang, wiki::compare_with_current_one)) } }
                        }
                    }
                }
            }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let labels = ["api".to_owned(), say!(lang, design::report).to_owned()];
    let by = |who| Author {
        who,
        href: Some("#".into()),
    };
    vec![
        (
            say!(lang, design::path_and_authors),
            html! {
                (breadcrumb(lang, &[("Wiki", "#".into()), (say!(lang, design::architecture), "#".into())]))
                div.row {
                    (byline(lang, &by(Who::Agent("codex-api")), html! { (say!(lang, design::created)) }, ago(3000)))
                    (byline(lang, &by(Who::Human("Ana Lima")), html! { (say!(lang, design::edited)) }, ago(5)))
                }
            },
        ),
        (
            say!(lang, wiki::on_this_page),
            contents(
                lang,
                [
                    (2, say!(lang, design::architecture), "a"),
                    (3, say!(lang, design::authentication), "b"),
                    (2, say!(lang, design::decisions), "c"),
                ]
                .into_iter(),
            ),
        ),
        (
            say!(lang, design::list_pages),
            page_list(
                lang,
                &[
                    PageItem {
                        id: "a",
                        title: say!(lang, design::load_report),
                        href: "#",
                        labels: &labels,
                        by: by(Who::Agent("codex-api")),
                        at: ago(12),
                    },
                    PageItem {
                        id: "b",
                        title: say!(lang, design::loose_ideas),
                        href: "#",
                        labels: &[],
                        by: by(Who::Human("Ana Lima")),
                        at: ago(1600),
                    },
                ],
            ),
        ),
        (
            say!(lang, design::versions),
            version_list(
                lang,
                &[
                    VersionItem {
                        number: 2,
                        href: "#",
                        diff: Some("#"),
                        since: None,
                        current: true,
                        what: html! { (say!(lang, design::explains_reconnection)) },
                        by: by(Who::Agent("codex-api")),
                        at: ago(12),
                    },
                    VersionItem {
                        number: 1,
                        href: "#",
                        diff: None,
                        since: Some("#"),
                        current: false,
                        what: html! {},
                        by: by(Who::Human("Ana Lima")),
                        at: ago(1600),
                    },
                ],
            ),
        ),
    ]
}
