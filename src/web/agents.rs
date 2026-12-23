//! The agents of a workspace: who they are, when they were last seen and, for admins, their tokens.

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::activity::role_label;
use super::board::card_path;
use super::{CsrfForm, Cx, WebResult, connect};
use crate::page::PageRequest;
use crate::service::agents::{self, Agent};
use crate::service::board::claims;
use crate::service::connect::Progress;
use crate::service::tokens::{self, Token};
use crate::service::{self, Role};
use crate::ui::form::{Form, focused_note, form, panel, submit};
use crate::ui::shell::{Nav, page_header, page_header_with};
use crate::ui::{Who, avatar, empty_state, relative_time, tag};
use crate::{App, Language};

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/agents", get(show).post(revoke))
        .route("/w/{ws}/agents/token", get(ask))
}

/// The page of the list that an agent is on, for who goes back to it.
fn list_path(cx: &Cx, cursor: Option<&str>, more: &[(&str, &str)]) -> String {
    let query: Vec<_> = cursor
        .map(|cursor| ("cursor", cursor))
        .into_iter()
        .chain(more.iter().copied())
        .collect();
    let mark = if query.is_empty() { "" } else { "?" };
    let query = serde_urlencoded::to_string(query).unwrap_or_default();
    format!("{}{mark}{query}", cx.path("agents"))
}

#[derive(Deserialize)]
struct After {
    /// The agent whose token was just revoked.
    revoked: Option<String>,
}

async fn show(
    State(app): State<App>,
    cx: Cx,
    Query(page): Query<PageRequest>,
    Query(after): Query<After>,
) -> WebResult<Html> {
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
                    li id={ "agent-" (agent.id) } {
                        (summary(lang, agent))
                        @if may_manage && after.revoked.as_ref() == Some(&agent.id) {
                            (focused_note(html! { (lang.pick("The token was revoked.", "O token foi revogado.")) }))
                        }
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

/// A token, and the way to the page that asks before it is taken away. A plain form, with no CSRF token to
/// end up in the address: it changes nothing.
fn token_row(cx: &Cx, agent: &Agent, token: &Token) -> Html {
    let lang = cx.lang;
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
    html! {
        form.form method="get" action=(cx.path("agents/token")) {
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
                    button name="ask" value="replace" aria-label=(replace) {
                        (lang.pick("Replace", "Trocar"))
                    }
                    button name="ask" value="revoke" aria-label=(revoke) { (lang.pick("Revoke", "Revogar")) }
                }
            }
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum What {
    Replace,
    Revoke,
}

#[derive(Deserialize)]
struct Asked {
    ask: What,
    agent: String,
    token: String,
}

/// Before a token is taken away: what stops, and what goes on.
async fn ask(State(app): State<App>, cx: Cx, Query(asked): Query<Asked>) -> WebResult<Response> {
    let lang = cx.lang;
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let about = connect::path(&cx, &asked.agent);
    let (name, id) = (asked.agent, asked.token);
    let found = app
        .call(move |app| {
            let working = tokens::list_working(app, &actor, &slug)?;
            let agent = agents::get(app, &actor, &slug, &name)?;
            let (this, others): (Vec<Token>, Vec<Token>) = working
                .into_iter()
                .filter(|token| token.agent_id == agent.id)
                .partition(|token| token.id == id);
            let token = match this.into_iter().next() {
                Some(token) => Some(token),
                // Revoked in the meantime, or never this agent's.
                None => {
                    tokens::get(app, &actor, &slug, &agent.id, &id)?;
                    None
                }
            };
            let held = claims::cards_held(app, &actor, &slug, &agent.id)?;
            let cursor = agents::cursor_to(app, &actor, &slug, &agent)?;
            // Of a suspended one nothing is replaced: the page that would give the new token says so.
            if matches!(asked.ask, What::Replace)
                && let Progress::Suspended { .. } =
                    service::connect::progress(app, &actor, &slug, Some(&agent.id))?
            {
                return Ok(None);
            }
            Ok(Some((agent, token, others.len(), held, cursor)))
        })
        .await?;
    let Some((agent, token, others, held, cursor)) = found else {
        return Ok(Redirect::to(&about).into_response());
    };
    let back = format!(
        "{}#agent-{}",
        list_path(&cx, cursor.as_deref(), &[]),
        agent.id
    );
    let Some(token) = token else {
        return Ok(Redirect::to(&back).into_response());
    };
    let name = html! { strong { (agent.name) } };
    let used = match token.last_used_at {
        Some(at) => {
            let at = relative_time(lang, at);
            lang.pick(
                html! { "It was last used " (at) "." },
                html! { "O último uso foi " (at) "." },
            )
        }
        None => html! { (lang.pick("It was never used.", "Ele nunca foi usado.")) },
    };
    let stops = match asked.ask {
        What::Revoke => lang.pick(
            html! { "Whatever uses this token of " (name) " stops at its next call. " (used) },
            html! { "O que usa este token de " (name) " para na próxima chamada. " (used) },
        ),
        What::Replace => lang.pick(
            html! { "Whatever uses this token of " (name) " stops at its next call, until you give it the new one, which the next page shows. " (used) },
            html! { "O que usa este token de " (name) " para na próxima chamada, até você passar o token novo, que aparece na próxima página. " (used) },
        ),
    };
    let cards = html! {
        @for (at, key) in held.iter().enumerate() {
            @if at > 0 { ", " }
            a href=(card_path(cx.slug(), key)) { (key) }
        }
    };
    let connect = connect::path(&cx, &agent.id);
    let agents = cx.path("agents");
    let (title, action, to) = match asked.ask {
        What::Revoke => (
            lang.pick("Revoke token", "Revogar token"),
            "revoke",
            &agents,
        ),
        What::Replace => (
            lang.pick("Replace token", "Trocar token"),
            "again",
            &connect,
        ),
    };
    let to = Form {
        to,
        csrf: &cx.session.csrf,
        error: None,
    };
    let content = html! {
        (page_header(lang, title, false))
        (panel(&format!("{}: {} ({}…)", agent.name, token.label, token.prefix), None, form(&to, html! {
            (focused_note(stops))
            @if !held.is_empty() {
                p { (lang.pick(
                    html! { (name) " is working on " (cards) ". If it cannot go on, each claim runs out by itself, and the card is free for another agent." },
                    html! { (name) " está trabalhando em " (cards) ". Se não puder continuar, cada claim expira sozinho, e o card fica livre para outro agente." },
                )) }
            }
            @if others > 0 {
                p { (match others {
                    1 => lang.pick("It has 1 other token, which goes on working.".to_owned(), "Ele tem mais 1 token, que continua funcionando.".to_owned()),
                    _ => lang.pick(format!("It has {others} other tokens, which go on working."), format!("Ele tem mais {others} tokens, que continuam funcionando.")),
                }) }
            }
            input type="hidden" name="agent" value=(agent.id);
            input type="hidden" name="token" value=(token.id);
            div.row {
                (submit(action, title, true))
                a href=(back) { (lang.pick("Cancel", "Cancelar")) }
            }
        })))
    };
    Ok(cx.page(title, Nav::Agents, content).into_response())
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
    let (id, cursor) = app
        .call(move |app| {
            tokens::revoke(app, &actor, &slug, &agent, &token)?;
            let agent = agents::get(app, &actor, &slug, &agent)?;
            let cursor = agents::cursor_to(app, &actor, &slug, &agent)?;
            Ok((agent.id, cursor))
        })
        .await?;
    let to = list_path(&cx, cursor.as_deref(), &[("revoked", &id)]);
    Ok(Redirect::to(&to))
}
