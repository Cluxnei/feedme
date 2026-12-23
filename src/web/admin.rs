//! /admin: what the instance's admins do about abuse. To anybody else, logged in or not, none of it
//! exists. Accounts, names and dates only: there is no way from here into a workspace's content.

use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::{Extensions, HeaderMap, StatusCode, request::Parts};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::login::PASSWORD_CHECKS;
use super::{CsrfForm, Session, WebError, WebResult};
use crate::http::client_address;
use crate::page::{Page, PageRequest};
use crate::service::audit::{self, Entry, Via};
use crate::service::reports::{self, Summary};
use crate::service::suspensions::{
    self, About, Kind, NewSuspension, REASON_MAX, Refusal, Related, Subject, Suspension,
};
use crate::service::usage::{self, Flag, LISTED, Window};
use crate::service::{auth, database};
use crate::time::Timestamp;
use crate::ui::activity::{activity_item, activity_list};
use crate::ui::files::file_size;
use crate::ui::form::{
    Form, field, focused_note, form, panel, refusal, select, submit, text_input,
};
use crate::ui::layout::{Document, document};
use crate::ui::shell::{language_switch, page_header_with};
use crate::ui::usage::{Usage, usage_table};
use crate::ui::{Author, Who, avatar, empty_state, relative_time, tag};
use crate::{App, Error, Language, ui};

pub fn router() -> Router<App> {
    Router::new()
        .route("/admin", get(overview))
        .route("/admin/find", get(find))
        .route("/admin/log", get(log))
        .route("/admin/usage", get(show_usage))
        .route("/admin/database", get(show_database))
        .route("/admin/reports", get(list_reports))
        .route("/admin/reports/{id}", get(show_report).post(close_report))
        .route("/admin/users/{name}", get(show_user).post(change_user))
        .route(
            "/admin/workspaces/{name}",
            get(show_workspace).post(change_workspace),
        )
        .route(
            "/admin/agents/{ws}/{name}",
            get(show_agent).post(change_agent),
        )
}

/// A logged-in instance admin. A handler that takes one is not found by anybody else.
struct Superadmin {
    lang: Language,
    session: Session,
    here: String,
}

impl FromRequestParts<App> for Superadmin {
    type Rejection = WebError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> WebResult<Self> {
        let hidden = || WebError::from(Error::NotFound("page"));
        let Ok(lang) = Language::from_request_parts(parts, app).await;
        let session = match Session::from_request_parts(parts, app).await {
            Err(WebError::Login(_)) => return Err(hidden()),
            other => other?,
        };
        if !session.user.is_admin {
            return Err(hidden());
        }
        let here = parts.uri.path_and_query().map(ToString::to_string);
        Ok(Self {
            lang,
            session,
            here: here.unwrap_or_default(),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Suspensions,
    Reports,
    Usage,
    Database,
    Log,
}

impl Superadmin {
    fn page(&self, title: &str, tab: Option<Tab>, content: Html) -> Html {
        let lang = self.lang;
        let tabs = [
            (
                Tab::Suspensions,
                "/admin",
                lang.pick("Suspensions", "Suspensões"),
            ),
            (
                Tab::Reports,
                "/admin/reports",
                lang.pick("Reports", "Denúncias"),
            ),
            (Tab::Usage, "/admin/usage", lang.pick("Usage", "Uso")),
            (
                Tab::Database,
                "/admin/database",
                lang.pick("Database", "Banco de dados"),
            ),
            (Tab::Log, "/admin/log", lang.pick("Audit log", "Auditoria")),
        ];
        document(
            Document::new(lang, title),
            html! {
                main.admin.wide[matches!(tab, Some(Tab::Usage | Tab::Database))] {
                    (page_header_with(lang, title, false, html! {
                        a.action href="/workspaces" { (lang.pick("Leave administration", "Sair da administração")) }
                        (language_switch(lang, &self.session.csrf, &self.here))
                    }))
                    nav.tabs aria-label=(lang.pick("Administration", "Administração")) {
                        @for (this, href, label) in tabs {
                            a href=(href) aria-current=[(tab == Some(this)).then_some("page")] { (label) }
                        }
                    }
                    (content)
                }
            },
        )
    }
}

fn path(subject: &Subject) -> String {
    let kind = match subject.kind {
        Kind::User => "users",
        Kind::Agent => "agents",
        Kind::Workspace => "workspaces",
    };
    format!("/admin/{kind}/{}", subject.name)
}

fn kind_words(lang: Language, kind: Kind) -> &'static str {
    match kind {
        Kind::User => lang.pick("person", "pessoa"),
        Kind::Agent => lang.pick("agent", "agente"),
        Kind::Workspace => "workspace",
    }
}

// ---- What is suspended now ----

async fn overview(
    State(app): State<App>,
    admin: Superadmin,
    Query(page): Query<PageRequest>,
) -> WebResult<Html> {
    overview_page(&app, &admin, page, None).await
}

/// `missing` is what was looked for and is not there.
async fn overview_page(
    app: &App,
    admin: &Superadmin,
    page: PageRequest,
    missing: Option<(Kind, &str)>,
) -> WebResult<Html> {
    let lang = admin.lang;
    let actor = admin.session.actor.clone();
    let (list, unmanaged, waiting) = app
        .call(move |app| {
            Ok((
                suspensions::list(app, &actor, &page)?,
                suspensions::without_admin(app, &actor)?,
                reports::waiting(app, &actor)?,
            ))
        })
        .await?;
    let (kind, name) = missing.unwrap_or((Kind::User, ""));
    let content = html! {
        @if waiting > 0 {
            p.notice { a href="/admin/reports" { (match waiting {
                1 => lang.pick("1 report is waiting", "1 denúncia está esperando").to_owned(),
                _ => lang.pick(format!("{waiting} reports are waiting"), format!("{waiting} denúncias estão esperando")),
            }) } }
        }
        (panel(
            lang.pick("Find", "Encontrar"),
            Some(lang.pick(
                "By username, by workspace address, or an agent as workspace/agent.",
                "Pelo nome de usuário, pelo endereço do workspace, ou um agente como workspace/agente.",
            )),
            html! {
                form.form method="get" action="/admin/find" {
                    @if missing.is_some() {
                        (refusal(lang.pick(
                            "Nothing has exactly this name. Check the spelling and what you are looking for.",
                            "Nada tem exatamente esse nome. Confira como se escreve e o que você procura.",
                        )))
                    }
                    div.row {
                        label.unseen for="kind" { (lang.pick("What to find", "O que encontrar")) }
                        (select("kind", kind.as_str(), &[
                            (Kind::User.as_str(), lang.pick("Person", "Pessoa")),
                            (Kind::Agent.as_str(), lang.pick("Agent", "Agente")),
                            (Kind::Workspace.as_str(), lang.pick("Workspace", "Workspace")),
                        ]))
                        input name="name" value=(name) required maxlength="80" autocomplete="off"
                            autocapitalize="none" spellcheck="false" aria-label=(lang.pick("Exact name", "Nome exato"))
                            placeholder=(lang.pick("Exact name", "Nome exato"));
                        button { (lang.pick("Open", "Abrir")) }
                    }
                }
            },
        ))
        (panel(lang.pick("Suspended now", "Suspensos agora"), None, html! {
            @if list.items.is_empty() {
                (empty_state(
                    lang.pick("Nobody is suspended", "Ninguém está suspenso"),
                    html! { (lang.pick(
                        "Find a person, an agent or a workspace above to suspend it.",
                        "Encontre acima uma pessoa, um agente ou um workspace para suspender.",
                    )) },
                ))
            } @else {
                ul.items { @for suspension in &list.items { li { (summary(lang, suspension)) } } }
                @if let Some(cursor) = &list.next_cursor {
                    p { a href={ "/admin?cursor=" (cursor) } { (lang.pick("Older", "Mais antigos")) } }
                }
            }
        }))
        @if !unmanaged.is_empty() {
            (panel(
                lang.pick("Workspaces without an active admin", "Workspaces sem admin ativo"),
                Some(lang.pick(
                    "They go on for their members, but nobody can manage them. Name an admin with feedme admin set-member.",
                    "Continuam funcionando para os membros, mas ninguém pode administrá-los. Defina um admin com feedme admin set-member.",
                )),
                html! {
                    ul.items {
                        @for slug in &unmanaged { li { a href={ "/admin/workspaces/" (slug) } { (slug) } } }
                    }
                },
            ))
        }
    };
    let title = lang.pick("Suspensions", "Suspensões");
    Ok(admin.page(title, Some(Tab::Suspensions), content))
}

fn summary(lang: Language, suspension: &Suspension) -> Html {
    html! {
        div.row {
            a href=(path(&suspension.subject)) { (suspension.subject.name) }
            div.row.end {
                (tag(kind_words(lang, suspension.subject.kind)))
                @if suspension.ban { (tag(lang.pick("banned", "banido"))) }
                (relative_time(lang, suspension.created_at))
            }
        }
        p { (suspension.reason) }
        p.hint { (end_words(lang, suspension)) }
    }
}

fn end_words(lang: Language, suspension: &Suspension) -> String {
    match suspension.until {
        Some(until) => {
            let until = until.absolute(lang);
            lang.pick(format!("Until {until}."), format!("Até {until}."))
        }
        None => lang.pick("No end date.", "Sem data para terminar.").into(),
    }
}

#[derive(Deserialize)]
struct Find {
    kind: Kind,
    name: String,
}

async fn find(
    State(app): State<App>,
    admin: Superadmin,
    Query(Find { kind, name }): Query<Find>,
) -> WebResult<Response> {
    let name = name.trim().to_lowercase();
    let found = {
        let (actor, name) = (admin.session.actor.clone(), name.clone());
        app.call(move |app| suspensions::about(app, &actor, kind, &name))
            .await
    };
    match found {
        Ok(about) => Ok(Redirect::to(&path(&about.subject)).into_response()),
        Err(Error::NotFound(_) | Error::Invalid { .. }) => {
            let missing = Some((kind, name.as_str()));
            let page = overview_page(&app, &admin, PageRequest::default(), missing).await?;
            Ok((StatusCode::NOT_FOUND, page).into_response())
        }
        Err(error) => Err(error.into()),
    }
}

// ---- One person, agent or workspace ----

#[derive(Clone, Default, Deserialize)]
struct Change {
    action: String,
    reason: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    until: String,
    #[serde(default)]
    password: String,
}

async fn show_user(
    State(app): State<App>,
    admin: Superadmin,
    Path(name): Path<String>,
) -> WebResult<Html> {
    subject_page(&app, &admin, Kind::User, name, None).await
}

async fn show_workspace(
    State(app): State<App>,
    admin: Superadmin,
    Path(name): Path<String>,
) -> WebResult<Html> {
    subject_page(&app, &admin, Kind::Workspace, name, None).await
}

async fn show_agent(
    State(app): State<App>,
    admin: Superadmin,
    Path((ws, name)): Path<(String, String)>,
) -> WebResult<Html> {
    subject_page(&app, &admin, Kind::Agent, format!("{ws}/{name}"), None).await
}

async fn change_user(
    State(app): State<App>,
    admin: Superadmin,
    Path(name): Path<String>,
    headers: HeaderMap,
    extensions: Extensions,
    CsrfForm(change): CsrfForm<Change>,
) -> WebResult<Response> {
    let client = client_address(&app, &headers, &extensions);
    apply(&app, &admin, Kind::User, name, client, change).await
}

async fn change_workspace(
    State(app): State<App>,
    admin: Superadmin,
    Path(name): Path<String>,
    headers: HeaderMap,
    extensions: Extensions,
    CsrfForm(change): CsrfForm<Change>,
) -> WebResult<Response> {
    let client = client_address(&app, &headers, &extensions);
    apply(&app, &admin, Kind::Workspace, name, client, change).await
}

async fn change_agent(
    State(app): State<App>,
    admin: Superadmin,
    Path((ws, name)): Path<(String, String)>,
    headers: HeaderMap,
    extensions: Extensions,
    CsrfForm(change): CsrfForm<Change>,
) -> WebResult<Response> {
    let client = client_address(&app, &headers, &extensions);
    let name = format!("{ws}/{name}");
    apply(&app, &admin, Kind::Agent, name, client, change).await
}

async fn apply(
    app: &App,
    admin: &Superadmin,
    kind: Kind,
    name: String,
    client: String,
    change: Change,
) -> WebResult<Response> {
    let ban = match change.action.as_str() {
        "suspend" => Some(false),
        "ban" => Some(true),
        "reinstate" => None,
        _ => return Err(Error::BadRequest("unknown action".into()).into()),
    };
    // Each check of a password is slow on purpose.
    let _permit = PASSWORD_CHECKS.acquire().await;
    let done = {
        let actor = admin.session.actor.clone();
        let (name, change) = (name.clone(), change.clone());
        app.call(move |app| {
            let Some(ban) = ban else {
                return suspensions::reinstate(app, &actor, Via::Web, kind, &name, &change.reason);
            };
            let until = match change.until.as_str() {
                "" => None,
                day => Some(suspensions::parse_end(day)?),
            };
            auth::confirm_password(app, &actor, &change.password, &client)?;
            let new = NewSuspension {
                reason: change.reason,
                note: Some(change.note),
                until,
                ban,
            };
            let outcome = suspensions::suspend(app, &actor, Via::Web, kind, &name, new)?;
            Ok(outcome.suspension.subject)
        })
        .await
    };
    let error = match done {
        Ok(subject) => return Ok(Redirect::to(&path(&subject)).into_response()),
        Err(error) => error,
    };
    let Some(message) = explain(admin.lang, &error) else {
        return Err(error.into());
    };
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::CONFLICT);
    let refused = Some((&change, message.as_str()));
    let page = subject_page(app, admin, kind, name, refused).await?;
    Ok((status, page).into_response())
}

/// Why it was refused, and what to do. None for what is not about the form.
fn explain(lang: Language, error: &Error) -> Option<String> {
    let words = match error {
        Error::Suspending(refusal) => match refusal {
            Refusal::Yourself => lang.pick(
                "You cannot suspend yourself. Ask another admin of the instance.",
                "Você não pode suspender a si mesmo. Peça a outro admin da instância.",
            ),
            Refusal::LastAdmin => lang.pick(
                "This is the only admin of the instance who is not suspended. Make somebody else one first.",
                "Este é o único admin da instância que não está suspenso. Torne outra pessoa admin antes.",
            ),
            Refusal::OnlyPeopleAreBanned => lang.pick(
                "Only a person can be banned. Suspend it without an end date instead.",
                "Só dá para banir uma pessoa. Suspenda sem data para terminar.",
            ),
            Refusal::NotSuspended => lang.pick(
                "It is no longer suspended: it ended, or another admin ended it.",
                "A suspensão já não vale: terminou, ou outro admin a encerrou.",
            ),
            Refusal::Deactivated => lang.pick(
                "This agent was deactivated, and can never act again.",
                "Este agente foi desativado e nunca mais poderá agir.",
            ),
            // Of connecting an agent, not of a form here.
            Refusal::AgentSuspended => return None,
        },
        Error::Invalid { field, .. } => match *field {
            "password" => lang.pick(
                "That is not your password. Nothing was changed.",
                "Essa não é a sua senha. Nada foi alterado.",
            ),
            "until" => lang.pick(
                "The end has to be a day to come, and a ban has none: leave it empty.",
                "O fim precisa ser um dia futuro, e um banimento não tem fim: deixe em branco.",
            ),
            _ => {
                return Some(lang.pick(
                    format!("Write the reason and the note on one line each, of up to {REASON_MAX} characters."),
                    format!("Escreva o motivo e a nota em uma linha cada, de até {REASON_MAX} caracteres."),
                ));
            }
        },
        Error::RateLimited { .. } => lang.pick(
            "Too many wrong passwords. Try again in 15 minutes.",
            "Senhas erradas demais. Tente de novo em 15 minutos.",
        ),
        _ => return None,
    };
    Some(words.into())
}

async fn subject_page(
    app: &App,
    admin: &Superadmin,
    kind: Kind,
    name: String,
    refused: Option<(&Change, &str)>,
) -> WebResult<Html> {
    let lang = admin.lang;
    let actor = admin.session.actor.clone();
    let (about, history) = app
        .call(move |app| {
            let about = suspensions::about(app, &actor, kind, &name)?;
            let of = Some((kind, about.subject.id.as_str()));
            let history = audit::list(app, &actor, of, &PageRequest::default())?;
            Ok((about, history))
        })
        .await?;
    let itself = admin.session.actor.id() == Some(about.subject.id.as_str());
    // The form that was refused may not be there any more, to say it beside.
    let astray = refused.filter(|(change, _)| match change.action.as_str() {
        "reinstate" => about.suspension.is_none(),
        _ => itself || about.deactivated_at.is_some(),
    });
    let content = html! {
        @if let Some((_, message)) = astray { (refusal(message)) }
        (panel(lang.pick("Who this is", "Quem é"), None, facts(lang, &about)))
        @for other in &about.stopped_by {
            p.notice {
                (lang.pick(
                    html! { "Stopped as long as " a href=(path(&other.subject)) { (other.subject.name) } " is suspended." },
                    html! { "Parado enquanto " a href=(path(&other.subject)) { (other.subject.name) } " continuar suspenso." },
                ))
            }
        }
        @if let Some(suspension) = &about.suspension {
            (panel(
                if suspension.ban { lang.pick("Banned", "Banimento em vigor") } else { lang.pick("Suspended", "Suspensão em vigor") },
                None,
                html! {
                    (summary(lang, suspension))
                    @if let Some(note) = &suspension.note {
                        p { (lang.pick("Note for admins: ", "Nota para admins: ")) (note) }
                    }
                    p.hint { (lang.pick("Reference: ", "Referência: ")) code { (suspension.reference()) } }
                    (reinstate_form(admin, &about, refused))
                },
            ))
        }
        @if itself {
            p.notice { (lang.pick("This is you: only another admin of the instance can suspend you.", "Esta é a sua conta: só outro admin da instância pode suspender você.")) }
        } @else if about.deactivated_at.is_none() {
            (suspend_panel(admin, &about, refused))
        }
        @if !history.items.is_empty() {
            (panel(lang.pick("History", "Histórico"), None, entries(lang, &history)))
        }
    };
    Ok(admin.page(&about.subject.name, None, content))
}

fn facts(lang: Language, about: &About) -> Html {
    let kind = about.subject.kind;
    let related = |title: &str, list: &[Related]| {
        html! {
            @if !list.is_empty() {
                div.facts {
                    span.muted { (title) }
                    ul.links {
                        @for other in list {
                            li.row { a href=(path(&other.subject)) { (other.subject.name) } (tag(role(lang, other))) }
                        }
                    }
                }
            }
        }
    };
    let (people, agents) = match kind {
        Kind::Agent => (lang.pick("Answers to", "Responde a"), ""),
        Kind::User => ("", lang.pick("Their agents", "Os agentes dela")),
        Kind::Workspace => (
            lang.pick("People", "Pessoas"),
            lang.pick("Agents", "Agentes"),
        ),
    };
    html! {
        div.row {
            @match kind {
                Kind::User => (avatar(lang, Who::Human(&about.name))),
                Kind::Agent => (avatar(lang, Who::Agent(&about.name))),
                Kind::Workspace => {}
            }
            strong { (about.name) }
            (tag(kind_words(lang, kind)))
            @if about.is_admin { (tag(lang.pick("instance admin", "admin da instância"))) }
            @if about.deactivated_at.is_some() { (tag(lang.pick("deactivated", "desativado"))) }
            span.muted { (lang.pick("since ", "desde ")) (about.created_at.date(lang)) }
        }
        (related(people, &about.people))
        (related(lang.pick("In the workspaces", "Nos workspaces"), &about.workspaces))
        (related(agents, &about.agents))
    }
}

fn role(lang: Language, related: &Related) -> &'static str {
    match related.role {
        crate::service::Role::Viewer => lang.pick("viewer", "leitor"),
        crate::service::Role::Member => lang.pick("member", "membro"),
        crate::service::Role::Admin => lang.pick("admin", "admin"),
    }
}

fn post_to(admin: &Superadmin, about: &About, error: Option<&str>, content: Html) -> Html {
    let to = Form {
        to: &path(&about.subject),
        csrf: &admin.session.csrf,
        error,
    };
    form(&to, content)
}

fn reinstate_form(admin: &Superadmin, about: &About, refused: Option<(&Change, &str)>) -> Html {
    let lang = admin.lang;
    let mine = refused.filter(|(change, _)| change.action == "reinstate");
    let typed = mine.map_or("", |(change, _)| change.reason.as_str());
    let hint = match about.subject.kind {
        Kind::User => lang.pick(
            "For the audit log. They log in again, and their agents go on with the tokens they have.",
            "Para a auditoria. A pessoa entra de novo, e os agentes dela continuam com os tokens que já têm.",
        ),
        _ => lang.pick(
            "For the audit log. Agents go on with the tokens they have.",
            "Para a auditoria. Os agentes continuam com os tokens que já têm.",
        ),
    };
    post_to(
        admin,
        about,
        mine.map(|(_, message)| message),
        html! {
            (field(
                lang.pick("Why it ends now", "Por que termina agora"),
                Some(hint),
                text_input("reason", typed, REASON_MAX, true),
            ))
            (submit("reinstate", lang.pick("Reinstate", "Encerrar a suspensão"), true))
        },
    )
}

fn suspend_panel(admin: &Superadmin, about: &About, refused: Option<(&Change, &str)>) -> Html {
    let lang = admin.lang;
    let mine = refused.filter(|(change, _)| change.action != "reinstate");
    let blank = Change::default();
    let typed = mine.map_or(&blank, |(change, _)| change);
    let hint = match about.subject.kind {
        Kind::User => lang.pick(
            "It holds from their next request. Their agents stop too, in every workspace, and let go of their cards. The workspaces go on for the others.",
            "Vale já no próximo pedido. Os agentes dela também param, em todos os workspaces, e liberam os cards. Os workspaces continuam para os outros.",
        ),
        Kind::Agent => lang.pick(
            "It holds from its next request, and it lets go of its cards. It is told to stop and to tell its user.",
            "Vale já no próximo pedido, e ele libera os cards. O agente recebe a ordem de parar e avisar o usuário dele.",
        ),
        Kind::Workspace => lang.pick(
            "It holds from the next request: its members see why in the place of its pages, and its agents stop.",
            "Vale já no próximo pedido: os membros veem o motivo no lugar das páginas, e os agentes param.",
        ),
    };
    let title = if about.suspension.is_some() {
        lang.pick("Change the suspension", "Mudar a suspensão")
    } else {
        lang.pick("Suspend", "Suspender")
    };
    let content = html! {
        (field(
            lang.pick("Reason", "Motivo"),
            Some(lang.pick(
                "They read it: say what happened, in their language.",
                "É o que será mostrado: diga o que aconteceu, no idioma de quem vai ler.",
            )),
            text_input("reason", &typed.reason, REASON_MAX, true),
        ))
        (field(
            lang.pick("Note", "Nota"),
            Some(lang.pick("Optional, for the admins of the instance only.", "Opcional, só para os admins da instância.")),
            text_input("note", &typed.note, REASON_MAX, false),
        ))
        (field(
            lang.pick("Ends on", "Termina em"),
            Some(lang.pick(
                "Optional. It is over as that day begins, in UTC.",
                "Opcional. Acaba quando esse dia começa, em UTC.",
            )),
            html! { input type="date" name="until" value=(typed.until); },
        ))
        (field(
            lang.pick("Your password", "Sua senha"),
            None,
            html! { input type="password" name="password" required autocomplete="current-password"; },
        ))
        div.row {
            (submit("suspend", title, about.suspension.is_none()))
            @if about.subject.kind == Kind::User {
                (submit("ban", lang.pick("Ban", "Banir"), false))
                span.hint { (lang.pick(
                    "A ban has no end, and nobody can use the username again.",
                    "Um banimento não termina, e ninguém pode voltar a usar o nome de usuário.",
                )) }
            }
        }
    };
    panel(
        title,
        Some(hint),
        post_to(admin, about, mine.map(|(_, message)| message), content),
    )
}

// ---- Who uses it how much ----

#[derive(Deserialize)]
struct UsageQuery {
    #[serde(default = "a_day")]
    window: Window,
    #[serde(default)]
    kind: Option<usage::Kind>,
}

fn a_day() -> Window {
    Window::Day
}

async fn show_usage(
    State(app): State<App>,
    admin: Superadmin,
    Query(UsageQuery { window, kind }): Query<UsageQuery>,
) -> WebResult<Html> {
    let lang = admin.lang;
    let actor = admin.session.actor.clone();
    let rows = app
        .call(move |app| {
            // The last minute too, which is still in memory.
            usage::flush(app)?;
            usage::report(app, &actor, window, kind)
        })
        .await?;
    let kinds = [
        (None, lang.pick("Everything", "Tudo")),
        (Some(usage::Kind::Workspace), "Workspaces"),
        (Some(usage::Kind::User), lang.pick("People", "Pessoas")),
        (Some(usage::Kind::Agent), lang.pick("Agents", "Agentes")),
        (
            Some(usage::Kind::Address),
            lang.pick("Addresses", "Endereços"),
        ),
    ];
    let address = |window: Window, kind: Option<usage::Kind>| {
        let kind = kind.map(|kind| format!("&kind={}", kind.as_str()));
        format!(
            "/admin/usage?window={}{}",
            window.as_str(),
            kind.unwrap_or_default()
        )
    };
    let window_words = |window| match window {
        Window::Hour => lang.pick("Last hour", "Última hora"),
        Window::Day => lang.pick("Last day", "Último dia"),
        Window::Week => lang.pick("Last week", "Última semana"),
    };
    let shown: Vec<Usage> = rows.iter().map(|row| usage_row(lang, row)).collect();
    let content = html! {
        p.notice { (lang.pick(
            "Counts only, never what was asked for or written. They are kept for 30 days, and those of addresses for 7. The worst come first. Whoever is far over a limit is slowed down until it stops.",
            "Só contagens, nunca o que foi pedido ou escrito. Ficam guardadas por 30 dias, e as de endereços por 7. Os piores vêm primeiro. Quem passa muito de um limite é freado até parar.",
        )) }
        nav.tabs aria-label=(lang.pick("Period", "Período")) {
            @for other in Window::ALL {
                a href=(address(other, kind)) aria-current=[(other == window).then_some("true")] { (window_words(other)) }
            }
        }
        nav.tabs aria-label=(lang.pick("What to list", "O que listar")) {
            @for (other, words) in kinds {
                a href=(address(window, other)) aria-current=[(other == kind).then_some("true")] { (words) }
            }
        }
        @if rows.is_empty() {
            (empty_state(lang.pick("Nothing in this period", "Nada neste período"), html! {
                (lang.pick("Counts appear here within a minute.", "As contagens aparecem aqui em até um minuto."))
            }))
        } @else {
            (usage_table(lang, &shown))
            @if rows.len() == LISTED {
                p.hint { (lang.pick("Only the 100 worst are listed.", "Só os 100 piores aparecem.")) }
            }
        }
    };
    let title = lang.pick("Usage", "Uso");
    Ok(admin.page(title, Some(Tab::Usage), content))
}

/// What the database is doing, from the numbers in memory.
async fn show_database(State(app): State<App>, admin: Superadmin) -> WebResult<Html> {
    let lang = admin.lang;
    let actor = admin.session.actor.clone();
    let report = app.call(move |app| database::report(app, &actor)).await?;
    let since = relative_time(lang, Timestamp(report.since));
    let content = html! {
        p.notice {
            @if report.counting {
                (lang.pick(
                    html! { "Counted in memory since the server started, " (since) ": a restart begins again. Statements are those of the code, with ? for each value, never what people wrote." },
                    html! { "Contado na memória desde que o servidor iniciou, " (since) ": reiniciar zera tudo. As consultas são as do código, com ? no lugar de cada valor, nunca o que alguém escreveu." },
                ))
            } @else {
                (lang.pick(
                    "Counting is off (FEEDME_WATCH_DATABASE): only the sizes are known.",
                    "A contagem está desligada (FEEDME_WATCH_DATABASE): só os tamanhos são conhecidos.",
                ))
            }
        }
        (ui::database::database(lang, &report))
    };
    let title = lang.pick("Database", "Banco de dados");
    Ok(admin.page(title, Some(Tab::Database), content))
}

fn usage_row<'a>(lang: Language, row: &'a usage::Row) -> Usage<'a> {
    let kind = match row.kind {
        usage::Kind::Workspace => Some(Kind::Workspace),
        usage::Kind::User => Some(Kind::User),
        usage::Kind::Agent => Some(Kind::Agent),
        usage::Kind::Address => None,
    };
    let unusual = row.flags.iter().map(|flag| match flag {
        Flag::Limited => lang.pick("reached a limit", "atingiu um limite"),
        Flag::Refused => lang.pick("many refused logins", "muitos logins recusados"),
        Flag::Requests => lang.pick(
            "far more requests than usual",
            "muito mais pedidos do que o normal",
        ),
        Flag::Writes => lang.pick(
            "far more changes than usual",
            "muito mais mudanças do que o normal",
        ),
        Flag::Growth => lang.pick("growing fast", "crescendo rápido"),
    });
    Usage {
        kind: kind.map_or_else(
            || lang.pick("address", "endereço"),
            |kind| kind_words(lang, kind),
        ),
        name: &row.name,
        // One that is gone has no page: only its id is left.
        href: kind.filter(|_| row.name != row.id).map(|kind| {
            path(&Subject {
                kind,
                id: row.id.clone(),
                name: row.name.clone(),
            })
        }),
        suspended: row.suspended,
        unusual: unusual.collect(),
        requests: row.requests,
        writes: row.writes,
        refused: row.refused,
        limited: row.limited,
        storage: row.storage.zip(row.growth),
    }
}

// ---- What was reported ----

#[derive(Deserialize)]
struct ReportsQuery {
    #[serde(default)]
    closed: bool,
    /// The reference of the one that was just dealt with.
    done: Option<String>,
}

async fn list_reports(
    State(app): State<App>,
    admin: Superadmin,
    Query(ReportsQuery { closed, done }): Query<ReportsQuery>,
    Query(page): Query<PageRequest>,
) -> WebResult<Html> {
    let lang = admin.lang;
    let actor = admin.session.actor.clone();
    let list = app
        .call(move |app| reports::list(app, &actor, closed, &page))
        .await?;
    let tabs = [
        (false, "/admin/reports", lang.pick("Waiting", "Esperando")),
        (
            true,
            "/admin/reports?closed=true",
            lang.pick("Dealt with", "Resolvidas"),
        ),
    ];
    let content = html! {
        p.notice { (lang.pick(
            "What people and agents reported. Opening one shows a copy of what was reported and nothing else of the workspace, and is recorded in the audit log.",
            "O que pessoas e agentes denunciaram. Abrir uma denúncia mostra uma cópia do que foi denunciado e nada mais do workspace, e fica registrado na auditoria.",
        )) }
        nav.tabs aria-label=(lang.pick("Which reports", "Quais denúncias")) {
            @for (this, href, words) in tabs {
                a href=(href) aria-current=[(this == closed).then_some("true")] { (words) }
            }
        }
        // An address can have anything in it.
        @if let Some(done) = done.filter(|done| done.len() == 12 && done.bytes().all(|b| b.is_ascii_hexdigit())) {
            (focused_note(html! {
                (lang.pick(
                    html! { "The report " code { (done) } " was dealt with." },
                    html! { "A denúncia " code { (done) } " foi resolvida." },
                ))
            }))
        }
        @if list.items.is_empty() {
            (empty_state(lang.pick("No reports here", "Nenhuma denúncia aqui"), html! {
                (lang.pick("Everybody in a workspace can send one.", "Qualquer pessoa de um workspace pode enviar uma."))
            }))
        } @else {
            ul.items {
                @for report in &list.items {
                    li {
                        div.row {
                            a href={ "/admin/reports/" (report.reference) } { (report.reason) }
                            div.row.end { (tag(what_words(lang, &report.what))) (relative_time(lang, report.created_at)) }
                        }
                        p.hint { (parties(lang, report)) }
                    }
                }
            }
        }
        @if let Some(cursor) = &list.next_cursor {
            p { a href={ "/admin/reports?closed=" (closed) "&cursor=" (cursor) } { (lang.pick("More", "Mais")) } }
        }
    };
    let title = lang.pick("Reports", "Denúncias");
    Ok(admin.page(title, Some(Tab::Reports), content))
}

fn what_words(lang: Language, what: &str) -> &'static str {
    match what {
        "card" => lang.pick("a card", "um card"),
        "comment" => lang.pick("a comment", "um comentário"),
        "page" => lang.pick("a page", "uma página"),
        "file" => lang.pick("a file", "um arquivo"),
        _ => lang.pick("a whole workspace", "um workspace inteiro"),
    }
}

/// Who reported whom, and where.
fn parties(lang: Language, report: &Summary) -> Html {
    let link = |subject: &Subject| html! { a href=(path(subject)) { (subject.name) } };
    let workspace =
        html! { a href={ "/admin/workspaces/" (report.workspace) } { (report.workspace) } };
    let reporter = link(&report.reporter);
    match &report.author {
        Some(author) if report.what == "file" => lang.pick(
            html! { "Reported by " (reporter) ", attached by " (link(author)) ", in " (workspace) },
            html! { "Denúncia de " (reporter) ", arquivo de " (link(author)) ", em " (workspace) },
        ),
        Some(author) => lang.pick(
            html! { "Reported by " (reporter) ", written by " (link(author)) ", in " (workspace) },
            html! { "Denúncia de " (reporter) ", texto de " (link(author)) ", em " (workspace) },
        ),
        None => lang.pick(
            html! { "Reported by " (reporter) ", in " (workspace) },
            html! { "Denúncia de " (reporter) ", em " (workspace) },
        ),
    }
}

async fn show_report(
    State(app): State<App>,
    admin: Superadmin,
    Path(id): Path<String>,
) -> WebResult<Html> {
    report_page(&app, &admin, id, None).await
}

#[derive(Deserialize)]
struct Close {
    outcome: String,
}

async fn close_report(
    State(app): State<App>,
    admin: Superadmin,
    Path(id): Path<String>,
    CsrfForm(Close { outcome }): CsrfForm<Close>,
) -> WebResult<Response> {
    let lang = admin.lang;
    let done = {
        let (actor, id, outcome) = (admin.session.actor.clone(), id.clone(), outcome.clone());
        app.call(move |app| reports::close(app, &actor, Via::Web, &id, &outcome))
            .await
    };
    let (status, message) = match done {
        Ok(closed) => {
            // It is not in the list any more: the page opens right before the ones that are.
            let to = format!("/admin/reports?done={}", closed.reference);
            return Ok(Redirect::to(&to).into_response());
        }
        Err(Error::Invalid { .. }) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            lang.pick(
                "Say what was done, on one line.",
                "Diga o que foi feito, em uma linha.",
            ),
        ),
        Err(Error::Conflict(_)) => (
            StatusCode::CONFLICT,
            lang.pick(
                "Another admin has just dealt with this report.",
                "Outro admin acabou de resolver esta denúncia.",
            ),
        ),
        Err(error) => return Err(error.into()),
    };
    let page = report_page(&app, &admin, id, Some((&outcome, message))).await?;
    Ok((status, page).into_response())
}

async fn report_page(
    app: &App,
    admin: &Superadmin,
    id: String,
    refused: Option<(&str, &str)>,
) -> WebResult<Html> {
    let lang = admin.lang;
    let actor = admin.session.actor.clone();
    let report = app
        .call(move |app| reports::read(app, &actor, Via::Web, &id))
        .await?;
    let summary = &report.summary;
    let to = Form {
        to: &format!("/admin/reports/{}", summary.reference),
        csrf: &admin.session.csrf,
        error: refused
            .map(|(_, message)| message)
            .filter(|_| summary.closed_at.is_none()),
    };
    let content = html! {
        (panel(lang.pick("The report", "A denúncia"), None, html! {
            p { strong { (summary.reason) } }
            p.hint { (parties(lang, summary)) ", " (summary.created_at.absolute(lang)) }
        }))
        (panel(
            lang.pick("What was reported", "O que foi denunciado"),
            Some(match report.file {
                Some(_) => lang.pick(
                    "What the file was when it was reported. The file itself is not in the report, and only the workspace can open it.",
                    "O que o arquivo era quando foi denunciado. O arquivo em si não vem na denúncia, e só o workspace pode abri-lo.",
                ),
                None => lang.pick(
                    "A copy from when it was reported, as plain text: it may have changed since.",
                    "Uma cópia de quando foi denunciado, em texto puro: pode ter mudado depois.",
                ),
            }),
            html! {
                div.row { (tag(what_words(lang, &summary.what))) strong { (report.title) } }
                @if let Some(file) = &report.file {
                    div.facts {
                        span.muted { (lang.pick("Type", "Tipo")) } span { (file.kind) }
                        span.muted { (lang.pick("Size", "Tamanho")) } span { (file_size(lang, file.size)) " (" (file.size) " bytes)" }
                        span.muted { "SHA-256" } code { (file.sha256) }
                    }
                } @else if !report.body.is_empty() {
                    pre.reported tabindex="0" { (report.body) }
                } @else if report.title.is_empty() {
                    p { (lang.pick("The copy was dropped, 30 days after the report was dealt with.", "A cópia foi descartada, 30 dias depois de a denúncia ser resolvida.")) }
                }
            },
        ))
        @if let Some(at) = summary.closed_at {
            (panel(lang.pick("Dealt with", "Resolvida"), None, html! {
                @if let Some((_, message)) = refused { (refusal(message)) }
                p { (summary.outcome.as_deref().unwrap_or_default()) }
                p.hint { (at.absolute(lang)) }
            }))
        } @else {
            (panel(
                lang.pick("Mark as dealt with", "Marcar como resolvida"),
                Some(lang.pick(
                    "To suspend somebody, open them above first. Whoever reported is not told.",
                    "Para suspender alguém, abra antes a página dele acima. Quem denunciou não é avisado.",
                )),
                form(&to, html! {
                    (field(
                        lang.pick("What was done", "O que foi feito"),
                        Some(lang.pick("For the audit log.", "Para a auditoria.")),
                        text_input("outcome", refused.map_or("", |(typed, _)| typed), reports::REASON_MAX, true),
                    ))
                    (submit("close", lang.pick("Mark as dealt with", "Marcar como resolvida"), true))
                }),
            ))
        }
    };
    let title = lang.pick("Report", "Denúncia");
    Ok(admin.page(
        &format!("{title} {}", summary.reference),
        Some(Tab::Reports),
        content,
    ))
}

// ---- The audit log ----

async fn log(
    State(app): State<App>,
    admin: Superadmin,
    Query(page): Query<PageRequest>,
) -> WebResult<Html> {
    let lang = admin.lang;
    let actor = admin.session.actor.clone();
    let list = app
        .call(move |app| audit::list(app, &actor, None, &page))
        .await?;
    let content = html! {
        p.notice { (lang.pick(
            "Everything that admins of the instance did about abuse. Nothing here can be changed or deleted.",
            "Tudo o que os admins da instância fizeram contra abusos. Nada aqui pode ser alterado ou excluído.",
        )) }
        @if list.items.is_empty() {
            (empty_state(lang.pick("Nothing yet", "Nada ainda"), html! {
                (lang.pick("Suspensions and bans are recorded here.", "Suspensões e banimentos ficam registrados aqui."))
            }))
        } @else {
            (entries(lang, &list))
        }
        @if let Some(cursor) = &list.next_cursor {
            p { a href={ "/admin/log?cursor=" (cursor) } { (lang.pick("Older", "Mais antigos")) } }
        }
    };
    let title = lang.pick("Audit log", "Auditoria");
    Ok(admin.page(title, Some(Tab::Log), content))
}

fn entries(lang: Language, list: &Page<Entry>) -> Html {
    activity_list(html! {
        @for entry in &list.items {
            @let who = if entry.actor_id.is_some() { Who::Human(&entry.actor) } else { Who::System };
            // No link: what somebody did is in one workspace's activity, and this log is of none.
            @let by = Author { who, href: None };
            (activity_item(lang, entry.id, &by, describe(lang, entry), None, entry.created_at))
        }
    })
}

fn report_link(entry: &Entry) -> Html {
    let reference = entry.details["report"].as_str().unwrap_or_default();
    html! { a href={ "/admin/reports/" (reference) } { (reference) } }
}

fn describe(lang: Language, entry: &Entry) -> Html {
    let subject = html! { a href=(path(&entry.subject)) { (entry.subject.name) } };
    let until = entry.details["until"]
        .as_str()
        .and_then(|until| until.parse::<jiff::Timestamp>().ok())
        .map(|until| crate::time::Timestamp(until.as_millisecond()).absolute(lang));
    let what = match (entry.action.as_str(), until) {
        ("suspended", None) => lang.pick(
            html! { "suspended " (subject) },
            html! { "suspendeu " (subject) },
        ),
        ("suspended", Some(until)) => lang.pick(
            html! { "suspended " (subject) " until " (until) },
            html! { "suspendeu " (subject) " até " (until) },
        ),
        ("banned", _) => lang.pick(html! { "banned " (subject) }, html! { "baniu " (subject) }),
        ("reinstated", _) => lang.pick(
            html! { "ended the suspension of " (subject) },
            html! { "encerrou a suspensão de " (subject) },
        ),
        ("read_report", _) => {
            let report = report_link(entry);
            lang.pick(
                html! { "read the report " (report) " from " (subject) },
                html! { "leu a denúncia " (report) " de " (subject) },
            )
        }
        ("closed_report", _) => {
            let report = report_link(entry);
            lang.pick(
                html! { "dealt with the report " (report) " from " (subject) },
                html! { "resolveu a denúncia " (report) " de " (subject) },
            )
        }
        (other, _) => html! { (other) " " (subject) },
    };
    html! {
        (what) ": " em { (entry.reason) }
        @if entry.via == "cli" { " " (tag(lang.pick("command line", "linha de comando"))) }
    }
}
