//! /design: every component, with sample data. Public, since it shows nothing real.

use axum::extract::Query;
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use crate::App;
use crate::ui::layout::{Document, document};
use crate::ui::samples;

pub fn router() -> Router<App> {
    Router::new().route("/design", get(show))
}

#[derive(Deserialize)]
struct Theme {
    theme: Option<String>,
}

const TOKENS: [&str; 7] = ["bg", "surface", "line", "text", "muted", "accent", "ok"];

async fn show(Query(Theme { theme }): Query<Theme>) -> Html {
    let theme = theme
        .as_deref()
        .filter(|theme| matches!(*theme, "light" | "dark"));
    let options = [
        (None, "Sistema"),
        (Some("light"), "Claro"),
        (Some("dark"), "Escuro"),
    ];
    let content = html! {
        main.design {
            div.page-header {
                h1 { "Design system" }
                nav.row aria-label="Tema" {
                    @for (option, label) in options {
                        a href={ "/design" @if let Some(option) = option { "?theme=" (option) } }
                          aria-current=[(option == theme).then_some("true")] { (label) }
                    }
                }
            }
            section {
                h2 { "Cores" }
                div.row { @for token in TOKENS { span class={ "swatch " (token) } { (token) } } }
            }
            @for (title, component) in samples() {
                section { h2 { (title) } (component) }
            }
        }
    };
    document(
        Document {
            title: "Design system",
            theme,
            events: None,
        },
        content,
    )
}
