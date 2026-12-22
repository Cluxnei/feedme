//! The agents of a workspace: who they are, when they were last seen and, for admins, their tokens.

use axum::extract::{Query, State};
use axum::response::Redirect;
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::activity::role_label;
use super::{CsrfForm, Cx, WebResult, connect};
use crate::page::PageRequest;
use crate::service::Role;
use crate::service::agents::{self, Agent};
use crate::service::tokens::{self, Token};
use crate::ui::form::{Form, form, submit};
use crate::ui::shell::{Nav, page_header_with};
use crate::ui::{Who, avatar, empty_state, relative_time, tag};
use crate::{App, Language};

pub fn router() -> Router<App> {
    Router::new().route("/w/{ws}/agents", get(show).post(revoke))
}

async fn show(State(app): State<App>, cx: Cx, Query(page): Query<PageRequest>) -> WebResult<Html> {
    let lang = cx.lang;
    let may_manage = cx.access.role >= Role::Admin;
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let (list, tokens) = app
        .call(move |app| {
            let list = agents::list(app, &actor, &slug, &page)?;
            let tokens = match may_manage {
                true => tokens::list_working(app, &actor, &slug)?,
                false => Vec::new(),
            };
            Ok((list, tokens))
        })
        .await?;
    let title = lang.pick("Agents", "Agentes");
    let content = html! {
        (page_header_with(lang, title, false, html! {
            a.action href=(cx.path("connect")) { (lang.pick("Connect an agent", "Conectar um agente")) }
        }))
        @if list.items.is_empty() {
            (empty_state(
                lang.pick("No agents yet", "Nenhum agente ainda"),
                html! { (lang.pick(
                    "They create the cards and write the wiki. Connect the first one.",
                    "São eles que criam os cards e escrevem a wiki. Conecte o primeiro.",
                )) },
            ))
        } @else {
            ul.items.agents {
                @for agent in &list.items {
                    li {
                        (summary(lang, agent))
                        @if may_manage && agent.deactivated_at.is_none() {
                            @let mut own = tokens.iter().filter(|token| token.agent_id == agent.id).peekable();
                            @if own.peek().is_none() { (new_token(&cx, agent)) }
                            @for token in own { (token_row(&cx, agent, token)) }
                        }
                    }
                }
            }
            @if let Some(cursor) = &list.next_cursor {
                p { a href={ (cx.path("agents")) "?cursor=" (cursor) } { (lang.pick("More agents", "Mais agentes")) } }
            }
        }
    };
    Ok(cx.page(title, Nav::Agents, content))
}

fn summary(lang: Language, agent: &Agent) -> Html {
    html! {
        div.row {
            (avatar(lang, Who::Agent(&agent.name)))
            strong { (agent.name) }
            (tag(role_label(lang, agent.role.as_str())))
            span.muted {
                @if agent.deactivated_at.is_some() {
                    (lang.pick("deactivated", "desativado"))
                } @else if let Some(at) = agent.last_seen_at {
                    (lang.pick("last seen", "visto")) " " (relative_time(lang, at))
                } @else {
                    (lang.pick("never connected", "nunca se conectou"))
                }
            }
        }
    }
}

fn new_token(cx: &Cx, agent: &Agent) -> Html {
    let lang = cx.lang;
    let to = Form {
        to: &connect::path(cx, &agent.id),
        csrf: &cx.session.csrf,
        error: None,
    };
    form(
        &to,
        html! {
            input type="hidden" name="agent" value=(agent.id);
            div.row {
                span.muted { (lang.pick("No token: it cannot connect.", "Sem token: não consegue se conectar.")) }
                div.row.end { (submit("again", lang.pick("New token", "Novo token"), false)) }
            }
        },
    )
}

fn token_row(cx: &Cx, agent: &Agent, token: &Token) -> Html {
    let lang = cx.lang;
    let to = Form {
        to: &cx.path("agents"),
        csrf: &cx.session.csrf,
        error: None,
    };
    let (replace, revoke) = match lang {
        Language::English => (
            format!("Replace the token {} of {}", token.label, agent.name),
            format!("Revoke the token {} of {}", token.label, agent.name),
        ),
        Language::Portuguese => (
            format!("Trocar o token {} de {}", token.label, agent.name),
            format!("Revogar o token {} de {}", token.label, agent.name),
        ),
    };
    form(
        &to,
        html! {
            input type="hidden" name="agent" value=(agent.id);
            input type="hidden" name="token" value=(token.id);
            div.row {
                code { (token.prefix) "…" }
                span { (token.label) }
                span.muted {
                    @if let Some(at) = token.last_used_at {
                        (lang.pick("used", "usado")) " " (relative_time(lang, at))
                    } @else {
                        (lang.pick("never used", "nunca usado"))
                    }
                }
                div.row.end {
                    button name="action" value="again" formaction=(connect::path(cx, &agent.id)) aria-label=(replace) {
                        (lang.pick("Replace", "Trocar"))
                    }
                    button.quiet name="action" value="revoke" aria-label=(revoke) { (lang.pick("Revoke", "Revogar")) }
                }
            }
        },
    )
}

#[derive(Deserialize)]
struct Revoke {
    agent: String,
    token: String,
}

async fn revoke(
    State(app): State<App>,
    cx: Cx,
    CsrfForm(Revoke { agent, token }): CsrfForm<Revoke>,
) -> WebResult<Redirect> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    app.call(move |app| tokens::revoke(app, &actor, &slug, &agent, &token))
        .await?;
    Ok(Redirect::to(&cx.path("agents")))
}
