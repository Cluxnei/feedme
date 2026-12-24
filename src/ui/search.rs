use maud::{Html, html};

use super::{Sample, relative_time, tag};
use crate::Language;
use crate::service::search::{Direction, Piece, Snippet};
use crate::texts::say;
use crate::time::Timestamp;

pub fn search_form(lang: Language, action: &str, query: &str) -> Html {
    let label = say!(lang, search::search);
    html! {
        form.search role="search" action=(action) {
            input type="search" name="q" value=(query) placeholder=(label) aria-label=(label)
                  autofocus[query.is_empty()];
            button { (label) }
        }
    }
}

/// `kind` is the subject's type in words. Without a page to open, the title is not a link.
pub fn search_result(
    lang: Language,
    href: Option<&str>,
    title: &str,
    kind: &str,
    snippet: &Snippet,
    at: Timestamp,
) -> Html {
    html! {
        li.result {
            div.row {
                @if let Some(href) = href { a href=(href) { (title) } } @else { strong { (title) } }
                (tag(kind))
                span.spacer {}
                (relative_time(lang, at))
            }
            // Its paragraph's, of which it may be the middle: its own first letter does not tell.
            p dir=(snippet.direction().map_or("auto", Direction::name)) { (excerpt(snippet)) }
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
            (search_form(lang, "#", "login"))
            ol.results {
                (search_result(lang, Some("#"), say!(lang, design::limit_login_attempts), "card", &card, now))
                (search_result(lang, Some("#"), say!(lang, design::authentication), say!(lang, design::page), &page, now.plus_seconds(-90_000)))
            }
        },
    )]
}
