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
use crate::texts::{say, say_html};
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
    let title = say!(lang, agents::agents);
    let content = html! {
        (page_header_with(lang, title, false, html! {
            a.action href=(cx.path("connect")) { (say!(lang, agents::connect_agent)) }
        }))
        @if list.items.is_empty() {
            (empty_state(
                say!(lang, agents::no_agents_yet),
                html! { (say!(lang, agents::they_create_cards_and_write)) },
            ))
        } @else {
            ul.items.agents {
                @for agent in &list.items {
                    li id={ "agent-" (agent.id) } {
                        (summary(lang, agent))
                        @if may_manage && after.revoked.as_ref() == Some(&agent.id) {
                            (focused_note(html! { (say!(lang, agents::token_was_revoked)) }))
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
                p { a href={ (cx.path("agents")) "?cursor=" (cursor) } { (say!(lang, agents::more_agents)) } }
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
                    (say!(lang, agents::deactivated))
                } @else if let Some(at) = agent.last_seen_at {
                    (say_html!(lang, agents::last_seen, time = relative_time(lang, at)))
                } @else {
                    (say!(lang, agents::never_connected))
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
                span.muted { (say!(lang, agents::no_token_cannot_connect)) }
                div.row.end { (submit("again", say!(lang, agents::new_token), false)) }
            }
        },
    )
}

/// A token, and the way to the page that asks before it is taken away. A plain form, with no CSRF token to
/// end up in the address: it changes nothing.
fn token_row(cx: &Cx, agent: &Agent, token: &Token) -> Html {
    let lang = cx.lang;
    let (label, name) = (&token.label, &agent.name);
    let replace = say!(lang, agents::replace_token_of, label = label, name = name);
    let revoke = say!(lang, agents::revoke_token_of, label = label, name = name);
    html! {
        form.form method="get" action=(cx.path("agents/token")) {
            input type="hidden" name="agent" value=(agent.id);
            input type="hidden" name="token" value=(token.id);
            div.row {
                code { (token.prefix) "…" }
                span { (token.label) }
                span.muted {
                    @if let Some(at) = token.last_used_at {
                        (say_html!(lang, agents::used, time = relative_time(lang, at)))
                    } @else {
                        (say!(lang, agents::never_used))
                    }
                }
                div.row.end {
                    button name="ask" value="replace" aria-label=(replace) {
                        (say!(lang, agents::replace))
                    }
                    button name="ask" value="revoke" aria-label=(revoke) { (say!(lang, agents::revoke)) }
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
            say_html!(lang, agents::last_use, at = at)
        }
        None => html! { (say!(lang, agents::no_use)) },
    };
    let stops = match asked.ask {
        What::Revoke => say_html!(lang, agents::revoking_stops, name = name, used = used),
        What::Replace => say_html!(lang, agents::replacing_stops, name = name, used = used),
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
        What::Revoke => (say!(lang, agents::revoke_token), "revoke", &agents),
        What::Replace => (say!(lang, agents::replace_token), "again", &connect),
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
                p { (say_html!(lang, agents::is_working_on, name = name, cards = cards)) }
            }
            @if others > 0 {
                p { (say!(lang, agents::other_tokens, count = others)) }
            }
            input type="hidden" name="agent" value=(agent.id);
            input type="hidden" name="token" value=(token.id);
            div.row {
                (submit(action, title, true))
                a href=(back) { (say!(lang, agents::cancel)) }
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
