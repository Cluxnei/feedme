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
use crate::ui::connect::{Access, connected, waiting, ways};
use crate::ui::form::{Form, field, focused_note, form, name_input, panel, submit};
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
    let Some(message) = explain(cx.lang, &error) else {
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
    let refused = Refused { message, typed };
    let page = page(&app, &cx, agent, &url, Some(refused)).await?;
    Ok((status, retry_after, page).into_response())
}

struct Refused {
    message: String,
    /// The name that was asked for.
    typed: Option<String>,
}

/// What went wrong and what to do. None for what is not about the form.
fn explain(lang: Language, error: &Error) -> Option<String> {
    Some(match error {
        Error::Invalid { field: "name", .. } => lang
            .pick(
                "Use up to 32 lowercase letters, digits, “-” or “_”, starting with a letter or a digit.",
                "Use até 32 letras minúsculas sem acento, números, “-” ou “_”, começando com letra ou número.",
            )
            .into(),
        // A name that is taken, or an agent that was deactivated in the meantime.
        Error::Conflict(_) => lang
            .pick(
                "There is an agent with this name, or there was. Choose another name, or give that one a new token under Agents.",
                "Já existe ou existiu um agente com esse nome. Escolha outro, ou gere um token novo para ele em Agentes.",
            )
            .into(),
        Error::Suspending(Refusal::AgentSuspended) => lang
            .pick(
                "That agent is suspended by whoever runs this server, and cannot connect until that ends. Choose another name.",
                "Esse agente está suspenso por quem administra este servidor, e não consegue se conectar enquanto isso durar. Escolha outro nome.",
            )
            .into(),
        Error::RateLimited { retry_after } => {
            let minutes = retry_after.div_ceil(60);
            match lang {
                Language::English => {
                    format!("Too many tokens in a short time. Try again in {minutes} min.")
                }
                Language::Portuguese => {
                    format!("Muitos tokens em pouco tempo. Tente de novo em {minutes} min.")
                }
            }
        }
        _ => return None,
    })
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
    lang.pick("Connect an agent", "Conectar um agente")
}

fn whole(cx: &Cx, content: Html) -> Html {
    let lang = cx.lang;
    let content = html! {
        (page_header_with(lang, title(lang), false, html! {
            a.action href=(cx.path("board")) { (lang.pick("Skip to the board", "Ir para o board")) }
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
    };
    let agent = &setup.agent;
    whole(
        cx,
        html! {
            // For the script: loading the page again is not sending the form again.
            div data-once=(path(cx, &agent.id)) {
                (panel(
                    lang.pick("1. The agent and its token", "1. O agente e o token"),
                    None,
                    html! {
                        p.row { (avatar(lang, Who::Agent(&agent.name))) strong { (agent.name) } (tag(role_label(lang, agent.role.as_str()))) }
                        (focused_note(lang.pick(
                            html! { "The token of " (agent.name) " is ready, in step 2. It is shown only now: if you leave this page before using it, you get another and this one is revoked." },
                            html! { "O token de " (agent.name) " está pronto, no passo 2. Ele só aparece agora: se você sair desta página antes de usá-lo, vai receber outro, e este será revogado." },
                        )))
                    },
                ))
                (panel(lang.pick("2. Connect it", "2. Conecte"), None, ways(lang, &access)))
            }
            (panel(
                &format!("3. {}", first_call_title(lang)),
                None,
                watch(cx, &agent.id, &setup.token.token.id, waiting(lang, &agent.name, url)),
            ))
        },
    )
}

fn first_call_title(lang: Language) -> &'static str {
    lang.pick("The first call", "A primeira chamada")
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
    refused: Option<Refused>,
) -> WebResult<Html> {
    let lang = cx.lang;
    let progress = {
        let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
        app.call(move |app| connect::progress(app, &actor, &slug, agent.as_deref()))
            .await?
    };
    let message = refused.as_ref().map(|refused| refused.message.as_str());
    let typed = refused
        .as_ref()
        .and_then(|refused| refused.typed.as_deref());
    let here = cx.path("connect");
    let create = |name: &str, error: Option<&str>| {
        let to = Form {
            to: &here,
            csrf: &cx.session.csrf,
            error,
        };
        form(
            &to,
            html! {
                (field(
                    lang.pick("Name", "Nome"),
                    Some(lang.pick(
                        "How it signs what it does. It will read and write the board and the wiki, as a member.",
                        "É como ele assina o que faz. Ele vai ler e escrever no board e na wiki, como membro.",
                    )),
                    name_input(None, name, NAME_MAX),
                ))
                (submit("create", lang.pick("Create agent and token", "Criar agente e token"), true))
            },
        )
    };
    let content = match progress {
        Progress::Ask(admins) => panel(
            lang.pick("Ask an admin", "Peça a quem administra"),
            Some(lang.pick(
                "Only admins of this workspace create agents. These people can create yours:",
                "Só quem administra este workspace cria agentes. Estas pessoas podem criar o seu:",
            )),
            html! {
                ul.items {
                    @for admin in &admins {
                        li { div.row { (avatar(lang, Who::Human(&admin.display_name))) (admin.display_name) } }
                    }
                }
            },
        ),
        Progress::Start { suggested } => html! {
            p.notice { (lang.pick(
                "Agents do the work here, and people follow along. Create yours, hand it one text, and see its first call arrive on this page.",
                "Aqui os agentes trabalham e as pessoas acompanham. Crie o seu, passe um texto para ele e veja a primeira chamada chegar nesta página.",
            )) }
            (panel(
                lang.pick("1. The agent and its token", "1. O agente e o token"),
                None,
                create(typed.unwrap_or(&suggested), message),
            ))
        },
        Progress::Waiting { agent, token } => html! {
            (panel(
                lang.pick("Its token", "O token dele"),
                None,
                html! {
                    p { (lang.pick(
                        html! { strong { (agent.name) } " has a token that it has not used yet. If you have already set it up, start the agent and ask it something: its first call shows below. If you no longer have the token, get another, which revokes this one." },
                        html! { strong { (agent.name) } " tem um token que ainda não usou. Se você já o configurou, abra o agente e peça algo a ele: a primeira chamada aparece abaixo. Se não tem mais o token, gere outro, que revoga esse." },
                    )) }
                    (form(
                        &Form { to: &path(cx, &agent.id), csrf: &cx.session.csrf, error: message.filter(|_| typed.is_none()) },
                        html! {
                            input type="hidden" name="agent" value=(agent.id);
                            input type="hidden" name="token" value=(token.id);
                            (submit("again", lang.pick("New token", "Novo token"), false))
                        },
                    ))
                },
            ))
            (panel(first_call_title(lang), None, watch(cx, &agent.id, &token.id, waiting(lang, &agent.name, url))))
            (panel(
                lang.pick("Another agent", "Outro agente"),
                None,
                create(typed.unwrap_or_default(), message.filter(|_| typed.is_some())),
            ))
        },
        Progress::Connected { agent } => panel(
            first_call_title(lang),
            None,
            connected(lang, &agent.name, agent.last_seen_at, &cx.path("board")),
        ),
        Progress::Suspended { agent } => panel(
            lang.pick(
                "It cannot connect now",
                "Ele não consegue se conectar agora",
            ),
            None,
            html! {
                p.row { (avatar(lang, Who::Agent(&agent.name))) strong { (agent.name) } }
                p { (lang.pick(
                    "This agent is suspended by whoever runs this server. No token or code works for it until that ends, so there is none to give it here.",
                    "Este agente está suspenso por quem administra este servidor. Nenhum token ou código funciona para ele enquanto isso durar, por isso não há o que passar a ele aqui.",
                )) }
            },
        ),
    };
    Ok(whole(cx, content))
}
