use maud::{Html, html};

use super::{Sample, relative_time, tag};
use crate::Language;
use crate::service::search::Snippet;
use crate::time::Timestamp;

pub fn search_form(lang: Language, action: &str, query: &str) -> Html {
    let label = lang.pick("Search", "Buscar");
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
            p {
                @for (matched, text) in snippet.parts() {
                    @if matched { mark { (text) } } @else { (text) }
                }
            }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let now = Timestamp::now();
    let card = Snippet::sample(lang.pick(
        "…counts the [login] attempts per address, in memory…",
        "…conta as tentativas de [login] por endereço, em memória…",
    ));
    let page = Snippet::sample(lang.pick(
        "A [login] opens a session of 30 days in an HttpOnly cookie…",
        "O [login] abre uma sessão de 30 dias num cookie HttpOnly…",
    ));
    vec![(
        lang.pick("Search and result", "Busca e resultado"),
        html! {
            (search_form(lang, "#", "login"))
            ol.results {
                (search_result(lang, Some("#"), lang.pick("Limit login attempts", "Limitar tentativas de login"), "card", &card, now))
                (search_result(lang, Some("#"), lang.pick("Authentication", "Autenticação"), lang.pick("page", "página"), &page, now.plus_seconds(-90_000)))
            }
        },
    )]
}
