use maud::{Html, html};

use super::{Sample, relative_time, tag};
use crate::service::search::Snippet;
use crate::time::Timestamp;

pub fn search_form(action: &str, query: &str) -> Html {
    html! {
        form.search role="search" action=(action) {
            input type="search" name="q" value=(query) placeholder="Buscar" aria-label="Buscar"
                  autofocus[query.is_empty()];
            button { "Buscar" }
        }
    }
}

/// `kind` is the subject's type in words. Without a page to open, the title is not a link.
pub fn search_result(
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
                (relative_time(at))
            }
            p {
                @for (matched, text) in snippet.parts() {
                    @if matched { mark { (text) } } @else { (text) }
                }
            }
        }
    }
}

pub fn samples() -> Vec<Sample> {
    let now = Timestamp::now();
    let card = Snippet::sample("…conta as tentativas de [login] por endereço, em memória…");
    let page = Snippet::sample("O [login] abre uma sessão de 30 dias num cookie HttpOnly…");
    vec![(
        "Busca e resultado",
        html! {
            (search_form("#", "login"))
            ol.results {
                (search_result(Some("#"), "Limitar tentativas de login", "card", &card, now))
                (search_result(Some("#"), "Autenticação", "página", &page, now.plus_seconds(-90_000)))
            }
        },
    )]
}
