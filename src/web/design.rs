//! /design: every component, with sample data, in either language. Public, since it shows nothing
//! real.

use axum::extract::Query;
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use crate::texts::say;
use crate::ui::layout::{Document, document};
use crate::ui::samples;
use crate::{App, Language};

pub fn router() -> Router<App> {
    Router::new().route("/design", get(show))
}

#[derive(Deserialize)]
struct Options {
    theme: Option<String>,
    language: Option<Language>,
}

const TOKENS: [&str; 15] = [
    "bg", "surface", "ground", "list", "line", "text", "muted", "accent", "brand", "ok", "blue",
    "violet", "yellow", "green", "danger",
];

async fn show(reader: Language, Query(Options { theme, language }): Query<Options>) -> Html {
    let lang = language.unwrap_or(reader);
    let theme = theme
        .as_deref()
        .filter(|theme| matches!(*theme, "light" | "dark"));
    let themes = [
        (None, say!(lang, design::system)),
        (Some("light"), say!(lang, design::light)),
        (Some("dark"), say!(lang, design::dark)),
    ];
    let url = |theme: Option<&str>, lang: Language| {
        let theme = theme.map(|theme| format!("&theme={theme}"));
        format!(
            "/design?language={}{}",
            lang.code(),
            theme.unwrap_or_default()
        )
    };
    let content = html! {
        main.design {
            div.page-header {
                h1 { "Design system" }
                nav.row aria-label=(say!(lang, design::language)) {
                    @for option in Language::offered() {
                        a href=(url(theme, option)) lang=(option.code())
                          aria-current=[(option == lang).then_some("true")] { (option.name()) }
                    }
                }
                nav.row aria-label=(say!(lang, design::theme)) {
                    @for (option, label) in themes {
                        a href=(url(option, lang))
                          aria-current=[(option == theme).then_some("true")] { (label) }
                    }
                }
            }
            section {
                h2 { (say!(lang, design::colours)) }
                div.row { @for token in TOKENS { span class={ "swatch " (token) } { (token) } } }
            }
            @for (title, component) in samples(lang) {
                section { h2 { (title) } (component) }
            }
        }
    };
    document(
        Document {
            theme,
            ..Document::new(lang, "Design system")
        },
        content,
    )
}
