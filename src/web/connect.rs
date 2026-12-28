//! Connecting an agent: create it, take what connects it elsewhere, see its first call arrive.
//!
//! The token and the code are only in the answer to the form that made them: they are nowhere else to
//! show them again, so the page loaded any other way offers new ones.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::activity::role_label;
use super::{CsrfForm, Cx, WebResult};
use crate::http::{is_loopback, own_address};
use crate::service::connect::{self, Progress, Setup, Start};
use crate::service::suspensions::Refusal;
use crate::texts::{say, say_html};
use crate::ui::connect::{Access, connected, waiting, ways};
use crate::ui::form::{
    Form, Refused, checked, field, focused_note, form, name_input, panel, submit,
};
use crate::ui::shell::{Nav, page_header_with};
use crate::ui::{Who, avatar, live_region, tag};
use crate::{App, Error, Language};

/// Of an agent's name.
const NAME_MAX: usize = 32;

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/connect", get(show).post(begin))
        .route("/w/{ws}/connect/{agent}/{token}", get(first_call))
}

/// Where a form posts to get a new token for an agent. Loaded again, it is about that agent.
pub(super) fn path(cx: &Cx, agent: &str) -> String {
    cx.path(&format!("connect?agent={agent}"))
}

#[derive(Deserialize)]
struct Which {
    agent: Option<String>,
}

async fn show(
    State(app): State<App>,
    cx: Cx,
    Query(which): Query<Which>,
    headers: HeaderMap,
    uri: Uri,
) -> WebResult<Html> {
    let url = address(&app, &headers, &uri)?;
    page(&app, &cx, which.agent, &url, None).await
}

#[derive(Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Ask {
    Create {
        name: String,
    },
    Again {
        agent: String,
        /// The one to revoke.
        token: Option<String>,
    },
}

async fn begin(
    State(app): State<App>,
    cx: Cx,
    headers: HeaderMap,
    uri: Uri,
    CsrfForm(ask): CsrfForm<Ask>,
) -> WebResult<Response> {
    let url = address(&app, &headers, &uri)?;
    let begun = {
        let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
        let start = match ask.clone() {
            Ask::Create { name } => Start::New {
                name: name.trim().to_owned(),
            },
            Ask::Again { agent, token } => Start::Again {
                agent,
                replaces: token,
            },
        };
        app.call(move |app| connect::begin(app, &actor, &slug, &start))
            .await
    };
    let error = match begun {
        Ok(setup) => return Ok(set_up(&cx, &setup, &url).into_response()),
        Err(error) => error,
    };
    let Some((message, field)) = explain(cx.lang, &error) else {
        return Err(error.into());
    };
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::CONFLICT);
    let retry_after = match error {
        Error::RateLimited { retry_after } => Some([(header::RETRY_AFTER, retry_after)]),
        _ => None,
    };
    let (agent, typed) = match ask {
        Ask::Create { name } => (None, Some(name)),
        Ask::Again { agent, .. } => (Some(agent), None),
    };
    let refused = Rejected {
        message,
        field,
        typed,
    };
    let page = page(&app, &cx, agent, &url, Some(refused)).await?;
    Ok((status, retry_after, page).into_response())
}

struct Rejected {
    message: String,
    /// What it is about, if that is a field of the form.
    field: Option<&'static str>,
    /// The name that was asked for.
    typed: Option<String>,
}

/// What went wrong and what to do, with the field that it is about, if any. None for what is not about the form.
fn explain(lang: Language, error: &Error) -> Option<(String, Option<&'static str>)> {
    let words = match error {
        Error::Invalid { field: "name", .. } => say!(lang, connect::use_up_to_32_lowercase).into(),
        Error::Conflict(_) => say!(lang, connect::there_agent_with_this_name).into(),
        Error::Suspending(Refusal::AgentSuspended) => {
            say!(lang, connect::that_agent_suspended_by_whoever).into()
        }
        Error::Suspending(Refusal::Deactivated) => {
            say!(lang, connect::that_agent_deactivated_for_good).into()
        }
        Error::RateLimited { retry_after } => {
            let minutes = retry_after.div_ceil(60);
            return Some((
                say!(lang, connect::too_many_tokens, minutes = minutes),
                None,
            ));
        }
        _ => return None,
    };
    Some((words, Some("name")))
}

fn address(app: &App, headers: &HeaderMap, uri: &Uri) -> Result<String, Error> {
    own_address(app, headers, uri).ok_or_else(|| Error::BadRequest("no usable Host".into()))
}

/// Whether what is sent to it can be read on the way.
fn is_exposed(url: &str) -> bool {
    let host = url.strip_prefix("http://").and_then(|host| {
        let uri: Uri = host.parse().ok()?;
        uri.host().map(ToOwned::to_owned)
    });
    url.starts_with("http://") && !host.is_some_and(|host| is_loopback(&host))
}

fn title(lang: Language) -> &'static str {
    say!(lang, connect::connect_agent)
}

fn whole(cx: &Cx, content: Html) -> Html {
    let lang = cx.lang;
    let content = html! {
        (page_header_with(lang, title(lang), false, html! {
            a.action href=(cx.path("board")) { (say!(lang, connect::skip_to_board)) }
        }))
        (content)
    };
    cx.page(title(lang), Nav::Agents, content)
}

/// The one page with the token and the code.
fn set_up(cx: &Cx, setup: &Setup, url: &str) -> Html {
    let lang = cx.lang;
    let access = Access {
        url,
        exposed: is_exposed(url),
        token: &setup.token.secret,
        code: &setup.code.code,
        several_projects: cx.projects().iter().filter(|one| !one.archived).count() > 1,
    };
    let agent = &setup.agent;
    whole(
        cx,
        html! {
            // For the script: loading the page again is not sending the form again.
            div data-once=(path(cx, &agent.id)) {
                (panel(
                    say!(lang, connect::step_agent),
                    None,
                    html! {
                        p.row { (avatar(lang, Who::Agent(&agent.name))) strong { (agent.name) } (tag(role_label(lang, agent.role.as_str()))) }
                        (focused_note(say_html!(lang, connect::token_ready, name = agent.name)))
                    },
                ))
                (panel(say!(lang, connect::step_connect), None, ways(lang, &access)))
            }
            (panel(
                &third_step(lang),
                None,
                watch(cx, &agent.id, &setup.token.token.id, waiting(lang, &agent.name, url)),
            ))
        },
    )
}

fn third_step(lang: Language) -> String {
    format!("3. {}", first_call_title(lang))
}

/// A step that is still to come: its title alone.
fn later(title: &str) -> Html {
    html! { section.panel.later { header { h2 { (title) } } } }
}

fn first_call_title(lang: Language) -> &'static str {
    say!(lang, connect::first_call)
}

/// The part that says when the agent has called, by itself.
fn watch(cx: &Cx, agent: &str, token: &str, content: Html) -> Html {
    let url = cx.path(&format!("connect/{agent}/{token}"));
    html! { div role="status" { (live_region(&url, &["agent"], content)) } }
}

async fn first_call(
    State(app): State<App>,
    cx: Cx,
    Path((_, agent, token)): Path<(String, String, String)>,
    headers: HeaderMap,
    uri: Uri,
) -> WebResult<Html> {
    let url = address(&app, &headers, &uri)?;
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let state = app.call(move |app| connect::has_connected(app, &actor, &slug, &agent, &token));
    let (agent, came) = state.await?;
    Ok(if came {
        connected(cx.lang, &agent.name, agent.last_seen_at, &cx.path("board"))
    } else {
        waiting(cx.lang, &agent.name, &url)
    })
}

async fn page(
    app: &App,
    cx: &Cx,
    agent: Option<String>,
    url: &str,
    refused: Option<Rejected>,
) -> WebResult<Html> {
    let lang = cx.lang;
    let progress = {
        let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
        app.call(move |app| connect::progress(app, &actor, &slug, agent.as_deref()))
            .await?
    };
    let said = refused.as_ref().map(|refused| Refused {
        message: &refused.message,
        field: refused.field,
    });
    let typed = refused
        .as_ref()
        .and_then(|refused| refused.typed.as_deref());
    let here = cx.path("connect");
    let create = |name: &str, error: Option<Refused>| {
        let to = Form {
            to: &here,
            csrf: &cx.session.csrf,
            error,
        };
        form(
            &to,
            html! {
                (checked(error, "name", field(
                    say!(lang, connect::name),
                    Some(say!(lang, connect::how_signs_what_does_will)),
                    name_input(None, name, NAME_MAX, error),
                )))
                (submit("create", say!(lang, connect::create_agent_and_token), true))
            },
        )
    };
    let content = match progress {
        Progress::Ask(admins) => panel(
            say!(lang, connect::ask_admin),
            Some(say!(lang, connect::only_admins_this_workspace_create)),
            html! {
                ul.items {
                    @for admin in &admins {
                        li { div.row { (avatar(lang, Who::Human(&admin.display_name))) (admin.display_name) } }
                    }
                }
            },
        ),
        Progress::Start { suggested } => html! {
            p.notice { (say!(lang, connect::agents_do_work_here_and)) }
            (panel(
                say!(lang, connect::step_agent),
                None,
                create(typed.unwrap_or(&suggested), said),
            ))
            (later(say!(lang, connect::step_connect)))
            (later(&third_step(lang)))
        },
        Progress::Waiting { agent, token } => html! {
            (panel(
                say!(lang, connect::its_token),
                None,
                html! {
                    p { (say_html!(lang, connect::token_not_used_yet, name = agent.name)) }
                    (form(
                        &Form { to: &path(cx, &agent.id), csrf: &cx.session.csrf, error: said.filter(|_| typed.is_none()) },
                        html! {
                            input type="hidden" name="agent" value=(agent.id);
                            input type="hidden" name="token" value=(token.id);
                            (submit("again", say!(lang, connect::new_token), false))
                        },
                    ))
                },
            ))
            (panel(first_call_title(lang), None, watch(cx, &agent.id, &token.id, waiting(lang, &agent.name, url))))
            (panel(
                say!(lang, connect::another_agent),
                None,
                create(typed.unwrap_or_default(), said.filter(|_| typed.is_some())),
            ))
        },
        Progress::Connected { agent } => panel(
            first_call_title(lang),
            None,
            connected(lang, &agent.name, agent.last_seen_at, &cx.path("board")),
        ),
        Progress::Suspended { agent } => panel(
            say!(lang, connect::cannot_connect_now),
            None,
            html! {
                p.row { (avatar(lang, Who::Agent(&agent.name))) strong { (agent.name) } }
                p { (say!(lang, connect::this_agent_suspended_by_whoever)) }
            },
        ),
    };
    Ok(whole(cx, content))
}
