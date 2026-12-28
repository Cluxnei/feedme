use maud::{Html, html};

use super::shell::{Nav, icon};
use super::{Sample, in_column, relative_time};
use crate::Language;
use crate::service::board::Kind;
use crate::service::search::{Direction, Piece, Snippet};
use crate::texts::say;
use crate::time::Timestamp;

/// `kept` is what the search is narrowed to already, by the names of its fields.
pub fn search_form(
    lang: Language,
    action: &str,
    query: &str,
    kept: &[(&str, Option<&str>)],
) -> Html {
    let label = say!(lang, search::search);
    html! {
        form.search role="search" action=(action) {
            (icon(lang, Nav::Search))
            input type="search" name="q" value=(query) placeholder=(label) aria-label=(label)
                  autofocus[query.is_empty()];
            @for (name, value) in kept {
                @if let Some(value) = value { input type="hidden" name=(name) value=(value); }
            }
            button.primary { (label) }
        }
    }
}

pub struct SearchResult<'a> {
    pub href: &'a str,
    pub title: &'a Snippet,
    /// The place that its kind is in, whose icon it gets.
    pub icon: Nav,
    /// Its kind in words, or what says as much: the key and the column of a card.
    pub about: Html,
    pub snippet: &'a Snippet,
    pub at: Timestamp,
}

pub fn search_result(lang: Language, result: &SearchResult) -> Html {
    let direction = result.snippet.direction();
    html! {
        li.result {
            span.kind { (icon(lang, result.icon)) }
            a href=(result.href) { (excerpt(result.title)) }
            (relative_time(lang, result.at))
            div.about { (result.about) }
            // Its paragraph's, of which it may be the middle: its own first letter does not tell.
            p dir=(direction.map_or("auto", Direction::name)) { (excerpt(result.snippet)) }
        }
    }
}

/// What was searched for is marked. Code keeps its order in a text from right to left, without looking like code.
pub fn excerpt(snippet: &Snippet) -> Html {
    html! {
        @for run in snippet.pieces().chunk_by(|a, b| a.typed == b.typed) {
            @if run[0].typed { bdi dir="ltr" { (marked(run)) } } @else { (marked(run)) }
        }
    }
}

fn marked(pieces: &[Piece]) -> Html {
    html! {
        @for piece in pieces {
            @if piece.found { mark { (piece.text) } } @else { (piece.text) }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let now = Timestamp::now();
    let card = Snippet::sample(say!(lang, design::counts_login_attempts_per_address));
    let page = Snippet::sample(say!(lang, design::login_opens_session_30_days));
    vec![(
        say!(lang, design::search_and_result),
        html! {
            (search_form(lang, "#", "login", &[]))
            ol.results {
                (search_result(lang, &SearchResult {
                    href: "#",
                    title: &Snippet::sample(say!(lang, design::limit_login_attempts)),
                    icon: Nav::Board,
                    about: html! { span.key { "FEE-12" } (in_column(say!(lang, design::in_progress), Some(Kind::Doing))) },
                    snippet: &card,
                    at: now,
                }))
                (search_result(lang, &SearchResult {
                    href: "#",
                    title: &Snippet::sample(say!(lang, design::authentication)),
                    icon: Nav::Wiki,
                    about: html! { (say!(lang, design::page)) },
                    snippet: &page,
                    at: now.plus_seconds(-90_000),
                }))
            }
        },
    )]
}
