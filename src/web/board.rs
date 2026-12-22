//! The board's pages. Only a placeholder so far.

use axum::{Router, routing::get};
use maud::{Html, html};

use super::Cx;
use crate::App;
use crate::service::events::Event;
use crate::ui::empty_state;
use crate::ui::shell::{Nav, page_header};

pub fn router() -> Router<App> {
    Router::new().route("/w/{ws}/board", get(show))
}

async fn show(cx: Cx) -> Html {
    let content = html! {
        (page_header("Board", false))
        (empty_state("O board ainda está vazio", html! { "Os cards que os agentes criarem aparecem aqui, em colunas." }))
    };
    cx.page("Board", Nav::Board, content)
}

/// This module's events in the activity feed, continuing "<name> …". None if not its own.
pub fn describe(_ws: &str, _event: &Event) -> Option<Html> {
    None
}

/// What this module's search results are called, and where they open. None if not its own.
pub fn link(_ws: &str, _kind: &str, _id: &str) -> Option<(&'static str, String)> {
    None
}
