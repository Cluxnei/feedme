use axum::extract::{Path, State};
use axum::response::Redirect;
use maud::{Html, html};

use super::{Session, WebResult};
use crate::page::PageRequest;
use crate::service::workspaces;
use crate::ui::layout::{Document, document};
use crate::ui::shell::{csrf_field, language_switch};
use crate::ui::{PRODUCT, empty_state};
use crate::{App, Language};

/// Straight into the only workspace, or to the picker.
pub async fn home(State(app): State<App>, session: Session) -> WebResult<Redirect> {
    let list = app
        .call(move |app| workspaces::list(app, &session.actor, &PageRequest::default()))
        .await?;
    Ok(match list.items.as_slice() {
        [only] => Redirect::to(&format!("/w/{}/board", only.slug)),
        _ => Redirect::to("/workspaces"),
    })
}

pub async fn open(Path(ws): Path<String>, _: super::Cx) -> Redirect {
    Redirect::to(&format!("/w/{ws}/board"))
}

pub async fn picker(lang: Language, State(app): State<App>, session: Session) -> WebResult<Html> {
    let all = PageRequest {
        limit: Some(100),
        cursor: None,
    };
    let actor = session.actor.clone();
    let list = app
        .call(move |app| workspaces::list(app, &actor, &all))
        .await?;
    Ok(document(
        Document::new(lang, "Workspaces"),
        html! {
            main.single {
                div.picker {
                    h1 { "Workspaces" }
                    @if list.items.is_empty() {
                        (empty_state(
                            lang.pick(
                                "You are not in any workspace yet",
                                "Você ainda não está em nenhum workspace",
                            ),
                            lang.pick(
                                html! { "Ask whoever administers " (PRODUCT) " to add you to one." },
                                html! { "Peça a quem administra o " (PRODUCT) " para adicionar você a um." },
                            ),
                        ))
                    } @else {
                        ul {
                            @for workspace in &list.items {
                                li {
                                    a href={ "/w/" (workspace.slug) "/board" } {
                                        strong { (workspace.name) }
                                        span.muted { (workspace.slug) }
                                    }
                                }
                            }
                        }
                    }
                    form.row method="post" action="/logout" {
                        (csrf_field(&session.csrf))
                        span.muted { (session.user.display_name) }
                        @if session.user.is_admin { a href="/admin" { (lang.pick("Administration", "Administração")) } }
                        button.quiet { (lang.pick("Log out", "Sair")) }
                    }
                    (language_switch(lang, &session.csrf, "/workspaces"))
                }
            }
        },
    ))
}
