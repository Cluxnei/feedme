//! Tag, status, relative time and empty state.

use maud::{Html, html};

use super::Sample;
use crate::Language;
use crate::service::board::Kind;
use crate::texts::say;
use crate::time::Timestamp;

pub fn tag(label: &str) -> Html {
    html! { span.tag { (label) } }
}

/// A label of a card. Its colour comes out of its text, so that it is the same everywhere and nobody chooses it.
pub fn label(text: &str) -> Html {
    html! { span class={ "label hue-" (hue(text)) } { (text) } }
}

/// A column of the board, named in a sentence or a list, in the colour of its state. Without one if it is not known: an
/// event tells the name that the column had then.
pub fn in_column(name: &str, kind: Option<Kind>) -> Html {
    html! { em class={ "in-column " (kind.map_or("", |kind| kind.as_str())) } { (name) } }
}

/// One of the eight of `.hue-*`, by FNV-1a. Another way to count would give every label another colour.
fn hue(text: &str) -> u32 {
    let hash = text.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    // Stirred once more: `v1` and `v2` differ in their last letter alone.
    (hash ^ (hash >> 13)).wrapping_mul(0x9e37_79b1) >> 29
}

#[derive(Clone, Copy)]
pub enum Status {
    Open,
    Working,
    Blocked,
    Done,
}

/// The state is in the words and in the dot's shape, not only in its colour.
pub fn status(lang: Language, status: Status) -> Html {
    let (class, label) = match status {
        Status::Open => ("open", say!(lang, common::status_open)),
        Status::Working => ("working", say!(lang, common::status_in_progress)),
        Status::Blocked => ("blocked", say!(lang, common::status_blocked)),
        Status::Done => ("done", say!(lang, common::status_done)),
    };
    html! { span class={ "status " (class) } { (label) } }
}

/// A card linked to what the page shows. `archived` ones keep their state.
pub struct CardLink<'a> {
    pub key: &'a str,
    pub title: &'a str,
    pub href: &'a str,
    pub done: bool,
    pub archived: bool,
}

pub fn card_link(lang: Language, card: &CardLink) -> Html {
    html! {
        li.row {
            (status(lang, if card.done { Status::Done } else { Status::Open }))
            a href=(card.href) { (card.key) " " (card.title) }
            @if card.archived { (tag(say!(lang, common::card_archived))) }
        }
    }
}

pub fn page_link(lang: Language, title: &str, href: &str, archived: bool) -> Html {
    html! {
        li.row {
            a href=(href) { (title) }
            @if archived { (tag(say!(lang, common::page_archived))) }
        }
    }
}

/// `5 min ago`, with the full date on hover. The script keeps it current.
pub fn relative_time(lang: Language, at: Timestamp) -> Html {
    let words = ago(lang, Timestamp::now().0 - at.0).unwrap_or_else(|| at.date(lang));
    html! {
        time datetime=(at.rfc3339()) title=(at.absolute(lang)) { (words) }
    }
}

/// When an agent last said that it is still working. The words are read out, or are on hover.
pub fn sign_of_life(lang: Language, at: Timestamp) -> Html {
    let words = ago(lang, Timestamp::now().0 - at.0).unwrap_or_else(|| at.date(lang));
    let label = say!(lang, common::last_sign_of_life);
    html! {
        span.unseen { (label) " " }
        time datetime=(at.rfc3339()) title={ (label) ": " (at.absolute(lang)) } { (words) }
    }
}

/// None past a week: a date says more by then. assets/live.js counts the same way, with `ago_words`.
fn ago(lang: Language, milliseconds: i64) -> Option<String> {
    let minutes = milliseconds / 60_000;
    Some(match minutes {
        ..1 => say!(lang, common::now).into(),
        1..60 => say!(lang, common::minutes_ago, count = minutes),
        60..1440 => say!(lang, common::hours_ago, count = minutes / 60),
        1440..10_080 => say!(lang, common::days_ago, count = minutes / 1440),
        _ => return None,
    })
}

/// All that assets/live.js needs to say the same: `now`, then for each number up to 59 the digit of its plural, then
/// the forms of minutes, of hours and of days.
pub(super) fn ago_words(lang: Language) -> String {
    use crate::texts::common::{days_ago, hours_ago, minutes_ago};
    let (which, minutes) = minutes_ago.forms(lang);
    let mut words = vec![say!(lang, common::now).to_owned()];
    words.push((0..60).map(|number| which(number).to_string()).collect());
    for forms in [minutes, hours_ago.forms(lang).1, days_ago.forms(lang).1] {
        words.extend(forms.iter().map(|&form| form.to_owned()));
    }
    words.join("|")
}

/// `one, two and three`.
pub fn listed(lang: Language, items: &[String]) -> String {
    let mut list = items.first().cloned().unwrap_or_default();
    for (at, item) in items.iter().enumerate().skip(1) {
        list = if at + 1 == items.len() {
            say!(lang, common::list_last, list = list, item = item)
        } else {
            say!(lang, common::list_next, list = list, item = item)
        };
    }
    list
}

pub fn empty_state(title: &str, text: Html) -> Html {
    html! {
        div.empty {
            p.empty-title { (title) }
            p { (text) }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| relative_time(lang, Timestamp::now().plus_seconds(-60 * minutes));
    vec![
        (
            say!(lang, design::tag),
            html! { div.row { (tag("api")) (tag("infra")) (tag("bug")) } },
        ),
        (
            say!(lang, design::label),
            html! { div.labels { @for text in ["api", "muted", "surface", "bug", "PDF", "docker", "infra"] { (label(text)) } } },
        ),
        (
            say!(lang, design::status),
            html! {
                div.row {
                    (status(lang, Status::Open)) (status(lang, Status::Working))
                    (status(lang, Status::Blocked)) (status(lang, Status::Done))
                }
            },
        ),
        (
            say!(lang, design::linked_cards_and_pages),
            html! {
                ul.links {
                    (card_link(lang, &CardLink {
                        key: "FM-3",
                        title: say!(lang, design::export_wiki_page_as_markdown),
                        href: "#",
                        done: false,
                        archived: false,
                    }))
                    (card_link(lang, &CardLink {
                        key: "FM-4",
                        title: say!(lang, design::database_schema_and_migrations),
                        href: "#",
                        done: true,
                        archived: true,
                    }))
                    (page_link(lang, say!(lang, design::load_report), "#", false))
                    (page_link(lang, say!(lang, design::old_plan), "#", true))
                }
            },
        ),
        (
            say!(lang, design::relative_time),
            html! { div.row { (ago(0)) (ago(5)) (ago(130)) (ago(4000)) (ago(60_000)) } },
        ),
        (
            say!(lang, design::empty_state),
            empty_state(
                say!(lang, design::nothing_here_yet),
                html! {
                    (say!(lang, design::what_agents_create_appears_here))
                },
            ),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::{ago, hue};
    use crate::Language::{English, Portuguese};

    #[test]
    fn a_label_keeps_its_colour() {
        let labels = [
            "api", "bug", "docs", "infra", "search", "site", "etiqueta", "بحث",
        ];
        assert_eq!(labels.map(hue), [0, 3, 5, 7, 1, 4, 5, 7]);
    }

    #[test]
    fn wording() {
        const MINUTE: i64 = 60_000;
        for (minutes, english, portuguese) in [
            (-3, "now", "agora"),
            (0, "now", "agora"),
            (59, "59\u{a0}min ago", "há 59\u{a0}min"),
            (60, "1\u{a0}h ago", "há 1\u{a0}h"),
            (1440, "1\u{a0}d ago", "há 1\u{a0}d"),
        ] {
            assert_eq!(ago(English, minutes * MINUTE).unwrap(), english);
            assert_eq!(ago(Portuguese, minutes * MINUTE).unwrap(), portuguese);
        }
        assert_eq!(ago(English, 10_080 * MINUTE), None);
    }
}
