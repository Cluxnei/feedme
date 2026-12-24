//! Board column and card.

use maud::{Html, html};

use super::{Author, Sample, Who, avatar, label, relative_time, sign_of_life};
use crate::Language;
use crate::service::board::{Kind, Priority};
use crate::texts::say;
use crate::time::Timestamp;

pub struct Card<'a> {
    pub id: &'a str,
    pub key: &'a str,
    pub title: &'a str,
    pub href: &'a str,
    pub labels: &'a [&'a str],
    pub priority: Priority,
    /// `by` holds an active claim on it.
    pub working: bool,
    /// `by` was working on it and stopped giving signs, and nobody took over.
    pub silent: bool,
    /// Waits for another card.
    pub blocked: bool,
    /// Who holds it or went silent, or else who it is assigned to.
    pub by: Option<Author<'a>>,
    pub comments: usize,
    /// The last change, or the last sign of life of who is `working`.
    pub at: Timestamp,
}

/// The title's link covers the card, so that all of it opens it, except what the stylesheet puts
/// above. The accent border, and who holds it on the orange along its end, say that somebody is working on the card
/// right now.
pub fn card(lang: Language, card: &Card) -> Html {
    let holder = card.by.as_ref().filter(|_| card.working || card.silent);
    html! {
        article id={ "card-" (card.id) } class={ "card" @if card.working { " working" } } {
            a.card-title href=(card.href) aria-label={ (card.key) " " (card.title) } { (card.title) }
            @if !card.labels.is_empty() {
                div.labels { @for text in card.labels { (label(text)) } }
            }
            div.card-foot {
                span.key { (card.key) }
                (priority(lang, card.priority, false))
                @if card.comments > 0 { (comment_count(lang, card.comments)) }
                @if card.blocked { (blocked(lang)) }
                @if holder.is_none() {
                    span.card-when {
                        (relative_time(lang, card.at))
                        @if let Some(Author { who, href }) = &card.by {
                            a.who.face href=[href.as_ref()] { (avatar(lang, *who)) }
                        }
                    }
                }
            }
            @if let Some(by) = holder { (held(lang, by, card)) }
        }
    }
}

/// Which agent holds the card, or went silent on it.
fn held(lang: Language, by: &Author, card: &Card) -> Html {
    let name = by.who.name();
    let (label, words) = if card.working {
        let label = say!(lang, board::agent_in_progress, name = name);
        (label, name.to_owned())
    } else {
        let words = say!(lang, board::went_silent, name = name);
        (words.clone(), words)
    };
    html! {
        div.holder {
            a.who href=[by.href.as_ref()] aria-label=(label) { (avatar(lang, by.who)) span { (words) } }
            @if card.working { (sign_of_life(lang, card.at)) } @else { (relative_time(lang, card.at)) }
        }
    }
}

/// An icon, by its outlines on a 16-unit grid.
fn icon(outline: &str) -> Html {
    html! { svg viewBox="0 0 16 16" aria-hidden="true" { path d=(outline) {} } }
}

/// A balloon and a number: words would not fit beside the rest of the foot.
fn comment_count(lang: Language, count: usize) -> Html {
    let label = say!(lang, board::comment_count, count = count);
    html! {
        span.icon.bubbles role="img" aria-label=(label) title=(label) { (icon("M2 3h12v8H7.5L4.5 14v-3H2z")) (count) }
    }
}

/// That a card waits for another one.
pub fn blocked(lang: Language) -> Html {
    html! {
        span.icon.stopped {
            (icon("M8 2.2a5.8 5.8 0 1 0 0 11.6A5.8 5.8 0 0 0 8 2.2zM4 4l8 8"))
            span.says { (say!(lang, common::status_blocked)) }
        }
    }
}

/// How urgent a card is, by the shape of an icon and not only by its colour. `words` has the level beside it;
/// without them it is read out, or on hover. Nothing for a card without a priority.
pub fn priority(lang: Language, priority: Priority, words: bool) -> Html {
    let (class, outline, level, whole) = match priority {
        Priority::None => return html! {},
        Priority::Low => (
            "icon low",
            "M4 6l4 4 4-4",
            say!(lang, board::low),
            say!(lang, board::low_priority),
        ),
        Priority::Medium => (
            "icon medium",
            "M4 6h8M4 10h8",
            say!(lang, board::medium),
            say!(lang, board::medium_priority),
        ),
        Priority::High => (
            "icon high",
            "M4 10l4-4 4 4",
            say!(lang, board::high),
            say!(lang, board::high_priority),
        ),
        Priority::Urgent => (
            "icon urgent",
            "M4 8l4-4 4 4M4 12.5l4-4 4 4",
            say!(lang, board::urgent),
            say!(lang, board::urgent_priority),
        ),
    };
    html! {
        @if words { span class=(class) { (icon(outline)) span.says { (level) } } }
        @else { span class=(class) role="img" aria-label=(whole) title=(whole) { (icon(outline)) } }
    }
}

/// Columns, side by side. On a narrow screen they scroll sideways, one at a time. By its id, live
/// updates keep how far it is scrolled.
pub fn board(lang: Language, columns: Html) -> Html {
    html! { div.board #columns tabindex="0" role="region" aria-label=(say!(lang, board::board_columns)) { (columns) } }
}

/// Its head has the colour of what it means. The cards scroll by themselves on a wide screen: by their id, live updates
/// keep how far.
pub fn column(id: &str, name: &str, kind: Kind, count: usize, cards: Html) -> Html {
    html! {
        section class={ "column " (kind.as_str()) } id={ "column-" (id) } aria-label=(name) {
            h2 { span.column-name { (name) } span.count { (count) } }
            div.cards id={ "cards-" (id) } { (cards) }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let by = |who| {
        Some(Author {
            who,
            href: Some("#".into()),
        })
    };
    let base = Card {
        id: "1",
        key: "FM-1",
        title: say!(lang, design::limit_login_attempts_per_address),
        href: "#card-1",
        labels: &["api", say!(lang, design::security)],
        priority: Priority::High,
        working: true,
        silent: false,
        blocked: false,
        by: by(Who::Working("codex-api")),
        comments: 2,
        at: ago(3),
    };
    let blocked = Card {
        id: "2",
        key: "FM-2",
        title: say!(lang, design::publish_docker_image_with_each),
        href: "#card-2",
        labels: &["infra"],
        priority: Priority::Medium,
        working: false,
        silent: false,
        blocked: true,
        by: by(Who::Human("Ana Lima")),
        comments: 0,
        at: ago(200),
    };
    let open = Card {
        id: "3",
        key: "FM-3",
        title: say!(lang, design::export_wiki_page_as_markdown),
        href: "#card-3",
        labels: &[],
        priority: Priority::Urgent,
        working: false,
        silent: true,
        blocked: false,
        by: by(Who::Agent("gemini-qa")),
        comments: 0,
        at: ago(3000),
    };
    let done = Card {
        id: "4",
        key: "FM-4",
        title: say!(lang, design::database_schema_and_migrations),
        href: "#card-4",
        labels: &["infra"],
        priority: Priority::Low,
        working: false,
        silent: false,
        blocked: false,
        by: by(Who::Agent("claude-base")),
        comments: 5,
        at: ago(9000),
    };
    vec![(
        say!(lang, design::board_column_and_card),
        board(
            lang,
            html! {
                (column("todo", say!(lang, design::to_do), Kind::Todo, 1, card(lang, &open)))
                (column("doing", say!(lang, design::in_progress_2), Kind::Doing, 2, html! { (card(lang, &base)) (card(lang, &blocked)) }))
                (column("done", say!(lang, design::done), Kind::Done, 1, card(lang, &done)))
            },
        ),
    )]
}
