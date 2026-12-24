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
use crate::service::attachments::records;
use crate::service::attachments::scanner::WhenDown;
use crate::service::audit::{self, Entry, Via};
use crate::service::reports::{self, Summary};
use crate::service::suspensions::{
    self, About, Kind, NewSuspension, REASON_MAX, Refusal, Related, Subject, Suspension,
};
use crate::service::usage::{self, Flag, LISTED, Window};
use crate::service::{Role, auth, database};
use crate::texts::{say, say_html};
use crate::ui::activity::{activity_item, activity_list};
use crate::ui::brand::lockup;
use crate::ui::files::{file_size, mark_words, type_words};
use crate::ui::form::{
    Form, Refused, checked, danger, field, focused_note, form, panel, refusal, select, submit,
    text_input,
};
use crate::ui::layout::{Document, document};
use crate::ui::shell::language_switch;
use crate::ui::usage::{Usage, usage_table};
use crate::ui::{Author, Who, avatar, empty_state, relative_time, tag};
use crate::{App, Error, Language, ui};

pub fn router() -> Router<App> {
    Router::new()
        .route("/admin", get(overview))
        .route("/admin/find", get(find))
        .route("/admin/log", get(log))
        .route("/admin/overview", get(super::admin_overview::show))
        .route("/admin/usage", get(show_usage))
        .route("/admin/database", get(show_database))
        .route("/admin/reports", get(list_reports))
        .route("/admin/reports/{id}", get(show_report).post(close_report))
        .route("/admin/files", get(show_files))
        .route("/admin/files/find", get(find_file))
        .route("/admin/files/{id}", get(show_file).post(remove_file))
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
pub(super) struct Superadmin {
    pub lang: Language,
    pub session: Session,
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
pub(super) enum Tab {
    Overview,
    Suspensions,
    Reports,
    Files,
    Usage,
    Database,
    Log,
}

impl Superadmin {
    pub fn page(&self, title: &str, tab: Option<Tab>, content: Html) -> Html {
        let lang = self.lang;
        let tabs = [
            (Tab::Suspensions, "/admin", say!(lang, admin::suspensions)),
            (Tab::Reports, "/admin/reports", say!(lang, admin::reports)),
            (Tab::Files, "/admin/files", say!(lang, admin::files)),
            (
                Tab::Overview,
                "/admin/overview",
                say!(lang, overview::overview),
            ),
            (Tab::Usage, "/admin/usage", say!(lang, admin::usage)),
            (
                Tab::Database,
                "/admin/database",
                say!(lang, database::database),
            ),
            (Tab::Log, "/admin/log", say!(lang, admin::audit_log)),
        ];
        document(
            Document {
                orange: true,
                ..Document::new(lang, title)
            },
            html! {
                header.shell {
                    (lockup())
                    strong.name { (say!(lang, admin::administration)) }
                    span.spacer {}
                    (language_switch(lang, &self.session.csrf, &self.here))
                    a.leave href="/workspaces" { (say!(lang, admin::leave_administration)) }
                }
                main.admin.wide[matches!(tab, Some(Tab::Usage | Tab::Overview | Tab::Database))] {
                    h1 { (title) }
                    nav.tabs aria-label=(say!(lang, admin::administration)) {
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
        Kind::User => say!(lang, admin::kind_person),
        Kind::Agent => say!(lang, admin::kind_agent),
        Kind::Workspace => say!(lang, admin::kind_workspace),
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
        (scanner_notice(app, lang))
        @if waiting > 0 {
            p.notice { a href="/admin/reports" { (say!(lang, admin::reports_waiting, count = waiting)) } }
        }
        (panel(
            say!(lang, admin::find),
            Some(say!(lang, admin::by_username_by_workspace_address)),
            html! {
                form.form method="get" action="/admin/find" {
                    @let refused = missing.is_some().then(|| Refused {
                        message: say!(lang, admin::nothing_has_exactly_this_name),
                        field: Some("name"),
                    });
                    @let wrong = Refused::about(refused, "name");
                    div.row {
                        label.unseen for="kind" { (say!(lang, admin::what_to_find)) }
                        (select("kind", kind.as_str(), &[
                            (Kind::User.as_str(), say!(lang, admin::find_person)),
                            (Kind::Agent.as_str(), say!(lang, admin::find_agent)),
                            (Kind::Workspace.as_str(), say!(lang, admin::find_workspace)),
                        ]))
                        input name="name" value=(name) required maxlength="80" autocomplete="off"
                            autocapitalize="none" spellcheck="false" aria-label=(say!(lang, admin::exact_name))
                            aria-invalid=[wrong.map(|_| "true")] aria-describedby=[wrong]
                            placeholder=(say!(lang, admin::exact_name));
                        button { (say!(lang, admin::open)) }
                    }
                    @if let Some(refused) = refused { (refusal(refused.message)) }
                }
            },
        ))
        (panel(say!(lang, admin::suspended_now), None, html! {
            @if list.items.is_empty() {
                (empty_state(
                    say!(lang, admin::nobody_suspended),
                    html! { (say!(lang, admin::find_person_agent_or_workspace)) },
                ))
            } @else {
                ul.items { @for suspension in &list.items { li { (summary(lang, suspension)) } } }
                @if let Some(cursor) = &list.next_cursor {
                    p { a href={ "/admin?cursor=" (cursor) } { (say!(lang, admin::older)) } }
                }
            }
        }))
        @if !unmanaged.is_empty() {
            (panel(
                say!(lang, admin::workspaces_without_active_admin),
                Some(say!(lang, admin::they_go_on_for_their)),
                html! {
                    ul.items {
                        @for slug in &unmanaged { li { a href={ "/admin/workspaces/" (slug) } { (slug) } } }
                    }
                },
            ))
        }
    };
    let title = say!(lang, admin::suspensions);
    Ok(admin.page(title, Some(Tab::Suspensions), content))
}

fn summary(lang: Language, suspension: &Suspension) -> Html {
    html! {
        div.row {
            a href=(path(&suspension.subject)) { (suspension.subject.name) }
            div.row.end {
                (tag(kind_words(lang, suspension.subject.kind)))
                @if suspension.ban { (tag(say!(lang, admin::tag_banned))) }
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
            say!(lang, admin::until, until = until)
        }
        None => say!(lang, admin::no_end_date).into(),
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
    /// The reference of what the page showed that holds, empty for nothing. See `NewSuspension::shown`.
    shown: Option<String>,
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
    mut change: Change,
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
                let (reason, shown) = (&change.reason, change.shown.as_deref());
                return suspensions::reinstate(app, &actor, Via::Web, kind, &name, reason, shown);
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
                shown: change.shown,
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
    let Some((message, field)) = explain(admin.lang, &change, &error) else {
        return Err(error.into());
    };
    if matches!(
        error,
        Error::Suspending(Refusal::Changed | Refusal::Banned { .. })
    ) {
        // Told now, so the next time it is on purpose.
        change.shown = None;
    }
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::CONFLICT);
    let refusal = Refused {
        message: &message,
        field,
    };
    let refused = Some((&change, refusal));
    let page = subject_page(app, admin, kind, name, refused).await?;
    Ok((status, page).into_response())
}

/// Why it was refused, and what to do, with the field that it is about, if any. None for what is not about the form.
fn explain(
    lang: Language,
    change: &Change,
    error: &Error,
) -> Option<(String, Option<&'static str>)> {
    let about = match error {
        Error::Invalid { field, .. } => Some(*field),
        _ => None,
    };
    let words = match error {
        Error::Suspending(refusal) => match refusal {
            Refusal::Yourself => say!(lang, admin::you_cannot_suspend_yourself_ask),
            Refusal::LastAdmin => say!(lang, admin::this_only_admin_instance_who),
            Refusal::OnlyPeopleAreBanned => say!(lang, admin::only_person_can_banned_suspend),
            Refusal::NotSuspended => say!(lang, admin::no_longer_suspended_ended_or),
            Refusal::Deactivated => say!(lang, admin::this_agent_was_deactivated_and),
            Refusal::Changed | Refusal::Banned { .. } => {
                say!(lang, admin::changed_while_page_was_open)
            }
            // Of connecting an agent, not of a form here.
            Refusal::AgentSuspended => return None,
        },
        Error::Invalid { field, .. } => match *field {
            "password" => say!(lang, admin::that_not_your_password_nothing),
            "until" if change.action == "ban" => say!(lang, admin::end_has_to_day_to),
            "until" => say!(lang, admin::end_is_past),
            "reason" if change.reason.trim().is_empty() => say!(lang, admin::say_why),
            _ => {
                let words = say!(
                    lang,
                    admin::write_reason_and_note_on,
                    reason_max = REASON_MAX
                );
                return Some((words, about));
            }
        },
        Error::RateLimited { .. } => say!(lang, admin::too_many_wrong_passwords_try),
        _ => return None,
    };
    Some((words.into(), about))
}

async fn subject_page(
    app: &App,
    admin: &Superadmin,
    kind: Kind,
    name: String,
    refused: Option<(&Change, Refused<'_>)>,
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
        @if let Some((_, refused)) = astray { (refusal(refused.message)) }
        (panel(say!(lang, admin::who_this), None, facts(lang, &about)))
        @for other in &about.stopped_by {
            p.notice {
                (say_html!(lang, admin::stopped_by, name = html! { a href=(path(&other.subject)) { (other.subject.name) } }))
            }
        }
        @if let Some(suspension) = &about.suspension {
            (panel(
                if suspension.ban { say!(lang, admin::ban_in_force) } else { say!(lang, admin::suspension_in_force) },
                None,
                html! {
                    (summary(lang, suspension))
                    @if let Some(note) = &suspension.note {
                        p { (say!(lang, admin::note_for_admins, note = note)) }
                    }
                    p.hint { (say_html!(lang, admin::reference, reference = suspension.reference())) }
                    (reinstate_form(admin, &about, refused))
                },
            ))
        }
        @if itself {
            p.notice { (say!(lang, admin::this_you_only_another_admin)) }
        } @else if about.deactivated_at.is_none() {
            (suspend_panel(admin, &about, refused))
        }
        @if !history.items.is_empty() {
            (panel(say!(lang, admin::history), None, entries(lang, &history)))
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
        Kind::Agent => (say!(lang, admin::answers_to), ""),
        Kind::User => ("", say!(lang, admin::their_agents)),
        Kind::Workspace => (say!(lang, admin::people), say!(lang, admin::agents)),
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
            @if about.is_admin { (tag(say!(lang, admin::instance_admin))) }
            @if about.deactivated_at.is_some() { (tag(say!(lang, admin::deactivated))) }
            span.muted { (say!(lang, admin::since, date = about.created_at.date(lang))) }
        }
        (related(people, &about.people))
        (related(say!(lang, admin::in_workspaces), &about.workspaces))
        (related(agents, &about.agents))
    }
}

fn role(lang: Language, related: &Related) -> &'static str {
    match related.role {
        Some(Role::Viewer) => say!(lang, admin::role_viewer),
        Some(Role::Member) => say!(lang, admin::role_member),
        Some(Role::Admin) => say!(lang, admin::role_admin),
        None => say!(lang, admin::no_longer_in_the_workspace),
    }
}

fn post_to(admin: &Superadmin, about: &About, error: Option<Refused>, content: Html) -> Html {
    let to = Form {
        to: &path(&about.subject),
        csrf: &admin.session.csrf,
        error,
    };
    form(&to, content)
}

/// What the page shows that holds, to be sent back; or what was sent, when that was not what it was refused for.
fn shown(about: &About, typed: Option<&Change>) -> Html {
    let now = about.suspension.as_ref().map_or("", Suspension::reference);
    let shown = typed.and_then(|change| change.shown.as_deref());
    html! { input type="hidden" name="shown" value=(shown.unwrap_or(now)); }
}

fn reinstate_form(admin: &Superadmin, about: &About, refused: Option<(&Change, Refused)>) -> Html {
    let lang = admin.lang;
    let mine = refused.filter(|(change, _)| change.action == "reinstate");
    let typed = mine.map_or("", |(change, _)| change.reason.as_str());
    let error = mine.map(|(_, refused)| refused);
    let hint = match about.subject.kind {
        Kind::User => say!(lang, admin::for_audit_log_they_log),
        _ => say!(lang, admin::for_audit_log_agents_go),
    };
    post_to(
        admin,
        about,
        error,
        html! {
            (shown(about, mine.map(|(change, _)| change)))
            (checked(error, "reason", field(
                say!(lang, admin::why_ends_now),
                Some(hint),
                text_input("reason", typed, REASON_MAX, true, error),
            )))
            (submit("reinstate", say!(lang, admin::reinstate), true))
        },
    )
}

fn suspend_panel(admin: &Superadmin, about: &About, refused: Option<(&Change, Refused)>) -> Html {
    let lang = admin.lang;
    let mine = refused.filter(|(change, _)| change.action != "reinstate");
    let blank = Change::default();
    let typed = mine.map_or(&blank, |(change, _)| change);
    let error = mine.map(|(_, refused)| refused);
    let [end, password] = ["until", "password"].map(|name| Refused::about(error, name));
    let hint = match about.subject.kind {
        Kind::User => say!(lang, admin::holds_from_their_next_request),
        Kind::Agent => say!(lang, admin::holds_from_next_request_and),
        Kind::Workspace => say!(lang, admin::holds_from_next_request_members),
    };
    let title = if about.suspension.is_some() {
        say!(lang, admin::change_suspension)
    } else {
        say!(lang, admin::suspend)
    };
    let content = html! {
        (shown(about, mine.map(|(change, _)| change)))
        (checked(error, "reason", field(
            say!(lang, admin::reason),
            Some(say!(lang, admin::they_read_say_what_happened)),
            text_input("reason", &typed.reason, REASON_MAX, true, error),
        )))
        (checked(error, "note", field(
            say!(lang, admin::private_note),
            Some(say!(lang, admin::optional_for_admins_instance_only)),
            text_input("note", &typed.note, REASON_MAX, false, error),
        )))
        (checked(error, "until", field(
            say!(lang, admin::field_ends_on),
            Some(say!(lang, admin::optional_over_as_that_day)),
            html! { input type="date" name="until" value=(typed.until) aria-invalid=[end.map(|_| "true")] aria-describedby=[end]; },
        )))
        (checked(error, "password", field(
            say!(lang, admin::your_password),
            None,
            html! {
                input type="password" name="password" required autocomplete="current-password"
                    aria-invalid=[password.map(|_| "true")] aria-describedby=[password];
            },
        )))
        div.row {
            (danger("suspend", title, about.suspension.is_none()))
            @if about.subject.kind == Kind::User {
                (danger("ban", say!(lang, admin::ban), false))
                span.hint { (say!(lang, admin::ban_has_no_end_and)) }
            }
        }
    };
    panel(title, Some(hint), post_to(admin, about, error, content))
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
        (None, say!(lang, admin::everything)),
        (Some(usage::Kind::Workspace), say!(lang, admin::workspaces)),
        (Some(usage::Kind::User), say!(lang, admin::people)),
        (Some(usage::Kind::Agent), say!(lang, admin::agents)),
        (Some(usage::Kind::Address), say!(lang, admin::addresses)),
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
        Window::Hour => say!(lang, admin::last_hour),
        Window::Day => say!(lang, admin::last_day),
        Window::Week => say!(lang, admin::last_week),
    };
    let shown: Vec<Usage> = rows.iter().map(|row| usage_row(lang, row)).collect();
    let content = html! {
        p.notice { (say!(lang, admin::counts_only_never_what_was)) }
        nav.period aria-label=(say!(lang, admin::period)) {
            @for other in Window::ALL {
                a href=(address(other, kind)) aria-current=[(other == window).then_some("true")] { (window_words(other)) }
            }
        }
        nav.period aria-label=(say!(lang, admin::what_to_list)) {
            @for (other, words) in kinds {
                a href=(address(window, other)) aria-current=[(other == kind).then_some("true")] { (words) }
            }
        }
        @if rows.is_empty() {
            (empty_state(say!(lang, admin::nothing_in_this_period), html! {
                (say!(lang, admin::counts_appear_here_within_minute))
            }))
        } @else {
            (usage_table(lang, &shown))
            @if rows.len() == LISTED {
                p.hint { (say!(lang, admin::only_100_worst_listed)) }
            }
        }
    };
    let title = say!(lang, admin::usage);
    Ok(admin.page(title, Some(Tab::Usage), content))
}

/// What the database is doing, from the numbers in memory.
async fn show_database(State(app): State<App>, admin: Superadmin) -> WebResult<Html> {
    let lang = admin.lang;
    let actor = admin.session.actor.clone();
    let report = app.call(move |app| database::report(app, &actor)).await?;
    let title = say!(lang, database::database);
    let content = ui::database::database(lang, &report);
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
        Flag::Limited => say!(lang, admin::reached_limit),
        Flag::Refused => say!(lang, admin::many_refused_logins),
        Flag::Requests => say!(lang, admin::far_more_requests_than_usual),
        Flag::Writes => say!(lang, admin::far_more_changes_than_usual),
        Flag::Growth => say!(lang, admin::growing_fast),
    });
    Usage {
        kind: kind.map_or_else(
            || say!(lang, admin::kind_address),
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
        (
            false,
            "/admin/reports",
            say!(lang, admin::reports_not_dealt_with),
        ),
        (
            true,
            "/admin/reports?closed=true",
            say!(lang, admin::reports_dealt_with),
        ),
    ];
    let content = html! {
        p.notice { (say!(lang, admin::what_people_and_agents_reported)) }
        nav.period aria-label=(say!(lang, admin::which_reports)) {
            @for (this, href, words) in tabs {
                a href=(href) aria-current=[(this == closed).then_some("true")] { (words) }
            }
        }
        // An address can have anything in it.
        @if let Some(done) = done.filter(|done| done.len() == 12 && done.bytes().all(|b| b.is_ascii_hexdigit())) {
            (focused_note(html! {
                (say_html!(lang, admin::report_just_dealt_with, done = done))
            }))
        }
        @if list.items.is_empty() {
            (empty_state(say!(lang, admin::no_reports_here), html! {
                (say!(lang, admin::everybody_in_workspace_can_send))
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
            p { a href={ "/admin/reports?closed=" (closed) "&cursor=" (cursor) } { (say!(lang, admin::more)) } }
        }
    };
    let title = say!(lang, admin::reports);
    Ok(admin.page(title, Some(Tab::Reports), content))
}

fn what_words(lang: Language, what: &str) -> &'static str {
    match what {
        "card" => say!(lang, admin::what_card),
        "comment" => say!(lang, admin::what_comment),
        "page" => say!(lang, admin::what_page),
        "file" => say!(lang, admin::what_file),
        _ => say!(lang, admin::what_workspace),
    }
}

/// Who reported whom, and where.
fn parties(lang: Language, report: &Summary) -> Html {
    let link = |subject: &Subject| html! { a href=(path(subject)) { (subject.name) } };
    let workspace =
        html! { a href={ "/admin/workspaces/" (report.workspace) } { (report.workspace) } };
    let reporter = link(&report.reporter);
    match &report.author {
        Some(author) if report.what == "file" => say_html!(
            lang,
            admin::reported_file,
            reporter = reporter,
            author = link(author),
            workspace = workspace
        ),
        Some(author) => say_html!(
            lang,
            admin::reported_text,
            reporter = reporter,
            author = link(author),
            workspace = workspace
        ),
        None => say_html!(
            lang,
            admin::reported_by_in,
            reporter = reporter,
            workspace = workspace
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
    let (status, refused) = match done {
        Ok(closed) => {
            // It is not in the list any more: the page opens right before the ones that are.
            let to = format!("/admin/reports?done={}", closed.reference);
            return Ok(Redirect::to(&to).into_response());
        }
        Err(Error::Invalid { .. }) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Refused {
                message: say!(lang, admin::say_what_was_done_on),
                field: Some("outcome"),
            },
        ),
        Err(Error::Conflict(_)) => (
            StatusCode::CONFLICT,
            Refused {
                message: say!(lang, admin::another_admin_has_just_dealt),
                field: None,
            },
        ),
        Err(error) => return Err(error.into()),
    };
    let page = report_page(&app, &admin, id, Some((&outcome, refused))).await?;
    Ok((status, page).into_response())
}

async fn report_page(
    app: &App,
    admin: &Superadmin,
    id: String,
    refused: Option<(&str, Refused<'_>)>,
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
            .map(|(_, refused)| refused)
            .filter(|_| summary.closed_at.is_none()),
    };
    let content = html! {
        (panel(say!(lang, admin::panel_report), None, html! {
            p { strong { (summary.reason) } }
            p.hint { (parties(lang, summary)) ", " (summary.created_at.absolute(lang)) }
        }))
        (panel(
            say!(lang, admin::what_was_reported),
            Some(match report.file {
                Some(_) => say!(lang, admin::what_file_was_when_was),
                None => say!(lang, admin::copy_from_when_was_reported),
            }),
            html! {
                div.row { (tag(what_words(lang, &summary.what))) strong { (report.title) } }
                @if let Some(file) = &report.file {
                    div.facts {
                        span.muted { (say!(lang, admin::file_type)) } span { (file.kind) }
                        span.muted { (say!(lang, admin::file_size)) } span { (file_size(lang, file.size)) " (" (say!(lang, admin::exact_size, count = file.size)) ")" }
                        span.muted { "SHA-256" } code { (file.sha256) }
                    }
                    p { a href={ "/admin/files/" (report.subject_id) } { (say!(lang, admin::remove_this_file)) } }
                } @else if !report.body.is_empty() {
                    pre.reported tabindex="0" { (report.body) }
                } @else if report.title.is_empty() {
                    p { (say!(lang, admin::copy_was_dropped_30_days)) }
                }
            },
        ))
        @if let Some(at) = summary.closed_at {
            (panel(say!(lang, admin::this_report_dealt_with), None, html! {
                @if let Some((_, refused)) = refused { (refusal(refused.message)) }
                p { (summary.outcome.as_deref().unwrap_or_default()) }
                p.hint { (at.absolute(lang)) }
            }))
        } @else {
            (panel(
                say!(lang, admin::mark_as_dealt_with),
                Some(say!(lang, admin::to_suspend_somebody_open_them)),
                form(&to, html! {
                    (checked(to.error, "outcome", field(
                        say!(lang, admin::what_was_done),
                        Some(say!(lang, admin::for_audit_log)),
                        text_input("outcome", refused.map_or("", |(typed, _)| typed), reports::REASON_MAX, true, to.error),
                    )))
                    (submit("close", say!(lang, admin::mark_as_dealt_with), true))
                }),
            ))
        }
    };
    let title = say!(lang, admin::title_report);
    Ok(admin.page(
        &format!("{title} {}", summary.reference),
        Some(Tab::Reports),
        content,
    ))
}

// ---- Files ----

/// Told where the admins look first: until it is back, nobody attaches anything, or nobody reads what is new.
fn scanner_notice(app: &App, lang: Language) -> Html {
    let scanner = app.scanner();
    let down = scanner.and_then(|scanner| Some((scanner.down_since()?, scanner.when_down())));
    html! {
        @if let Some((since, then)) = down {
            p.error role="status" {
                @let since = since.absolute(lang);
                (match then {
                    WhenDown::Refuse => say!(lang, admin::antivirus_down_refuses, since = since),
                    WhenDown::Hold => say!(lang, admin::antivirus_down_holds, since = since),
                })
            }
        }
    }
}

#[derive(Deserialize)]
struct FilesQuery {
    /// How many were just removed.
    removed: Option<u32>,
    /// What was looked for is not there.
    missing: Option<String>,
}

async fn show_files(
    State(app): State<App>,
    admin: Superadmin,
    Query(query): Query<FilesQuery>,
    Query(page): Query<PageRequest>,
) -> WebResult<Html> {
    let lang = admin.lang;
    let actor = admin.session.actor.clone();
    let (refused, infected) = app
        .call(move |app| {
            Ok((
                records::refusals(app, &actor)?,
                records::infected(app, &actor, &page)?,
            ))
        })
        .await?;
    let periods = [
        say!(lang, admin::refused_today),
        say!(lang, admin::refused_week),
        say!(lang, admin::refused_all),
    ];
    let content = html! {
        @if let Some(count) = query.removed {
            (focused_note(html! { (say!(lang, admin::files_removed, count = count)) }))
        }
        (scanner_notice(&app, lang))
        (panel(
            say!(lang, admin::refused_files),
            Some(say!(lang, admin::refused_files_hint)),
            html! {
                @if refused.is_empty() {
                    p { (say!(lang, admin::no_refused_files)) }
                } @else {
                    div.usage tabindex="0" role="region" aria-label=(say!(lang, admin::refused_files)) {
                        table {
                            thead { tr {
                                th scope="col" { (say!(lang, admin::refused_reason)) }
                                @for period in periods { th.number scope="col" { (period) } }
                            } }
                            tbody {
                                @for row in &refused {
                                    tr {
                                        th scope="row" { div.row { (mark_words(lang, &row.reason)) code.muted { (row.reason) } } }
                                        @for count in [row.day, row.week, row.all] { td.number { (lang.number(count)) } }
                                    }
                                }
                            }
                        }
                    }
                }
            },
        ))
        (panel(
            say!(lang, admin::malware_found),
            Some(if app.scanner().is_some() {
                say!(lang, admin::malware_found_hint)
            } else {
                say!(lang, admin::no_antivirus)
            }),
            html! {
                @for found in &infected.items {
                    div.facts {
                        span.muted { (found.created_at.absolute(lang)) }
                        div {
                            strong { (found.signature) } " "
                            a href={ "/admin/" @if found.author_kind == "agent" { "agents/" } @else { "users/" } (found.author) } { (found.author) }
                            p.hint { (type_words(lang, &found.kind)) ", " (file_size(lang, found.size)) ", " (found.workspace) }
                            @if let Some(id) = &found.attachment_id {
                                a href={ "/admin/files/" (id) } { (say!(lang, admin::remove_this_file)) }
                            }
                        }
                    }
                }
                @if let Some(cursor) = &infected.next_cursor {
                    p { a href={ "/admin/files?cursor=" (cursor) } { (say!(lang, admin::older)) } }
                }
            },
        ))
        (panel(
            say!(lang, admin::remove_a_file),
            Some(say!(lang, admin::remove_a_file_hint)),
            html! {
                form.form method="get" action="/admin/files/find" {
                    @let refused = query.missing.is_some().then(|| Refused {
                        message: say!(lang, admin::no_file_with_id),
                        field: Some("id"),
                    });
                    @let wrong = Refused::about(refused, "id");
                    div.row {
                        input name="id" value=[&query.missing] required maxlength="80" autocomplete="off" aria-label=(say!(lang, admin::file_id))
                            aria-invalid=[wrong.map(|_| "true")] aria-describedby=[wrong];
                        button { (say!(lang, admin::find_file)) }
                    }
                    @if let Some(refused) = refused { (refusal(refused.message)) }
                }
            },
        ))
    };
    Ok(admin.page(say!(lang, admin::files), Some(Tab::Files), content))
}

#[derive(Deserialize)]
struct FindFile {
    id: String,
}

async fn find_file(
    State(app): State<App>,
    admin: Superadmin,
    Query(FindFile { id }): Query<FindFile>,
) -> WebResult<Redirect> {
    let actor = admin.session.actor.clone();
    let query = serde_urlencoded::to_string([("missing", &id)]).unwrap_or_default();
    let found = app.call(move |app| records::facts(app, &actor, &id)).await;
    match found {
        Ok(facts) => Ok(Redirect::to(&format!("/admin/files/{}", facts.id))),
        Err(Error::NotFound(_)) => Ok(Redirect::to(&format!("/admin/files?{query}"))),
        Err(error) => Err(error.into()),
    }
}

async fn show_file(
    State(app): State<App>,
    admin: Superadmin,
    Path(id): Path<String>,
) -> WebResult<Html> {
    file_page(&app, &admin, id, None).await
}

#[derive(Deserialize)]
struct RemoveFile {
    reason: String,
    /// `one`, or `all` with the same bytes.
    action: String,
    /// How many the admin was told of, for `all`.
    #[serde(default)]
    copies: i64,
}

async fn remove_file(
    State(app): State<App>,
    admin: Superadmin,
    Path(id): Path<String>,
    CsrfForm(sent): CsrfForm<RemoveFile>,
) -> WebResult<Response> {
    let lang = admin.lang;
    let reason = sent.reason.clone();
    let done = {
        let (actor, id) = (admin.session.actor.clone(), id.clone());
        app.call(move |app| {
            if sent.action != "all" {
                return records::remove(app, &actor, Via::Web, &id, &sent.reason).map(|_| 1);
            }
            // Only as many as were agreed to.
            if records::facts(app, &actor, &id)?.copies > sent.copies {
                return Err(Error::Conflict("there are more by now".into()));
            }
            records::remove_copies(app, &actor, Via::Web, &id, &sent.reason)
        })
        .await
    };
    let (status, refused) = match done {
        Ok(count) => {
            let to = format!("/admin/files?removed={count}");
            return Ok(Redirect::to(&to).into_response());
        }
        Err(Error::Invalid { .. }) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Refused {
                message: say!(lang, admin::say_why),
                field: Some("reason"),
            },
        ),
        Err(Error::Conflict(_)) => (
            StatusCode::CONFLICT,
            Refused {
                message: say!(lang, admin::more_copies_by_now),
                field: None,
            },
        ),
        Err(error) => return Err(error.into()),
    };
    let page = file_page(&app, &admin, id, Some((&reason, refused))).await?;
    Ok((status, page).into_response())
}

async fn file_page(
    app: &App,
    admin: &Superadmin,
    id: String,
    refused: Option<(&str, Refused<'_>)>,
) -> WebResult<Html> {
    let lang = admin.lang;
    let actor = admin.session.actor.clone();
    let facts = app
        .call(move |app| records::facts(app, &actor, &id))
        .await?;
    let to = Form {
        to: &format!("/admin/files/{}", facts.id),
        csrf: &admin.session.csrf,
        error: refused.map(|(_, refused)| refused),
    };
    let (copies, workspaces) = (facts.copies, facts.workspaces);
    let content = html! {
        (panel(say!(lang, admin::the_file), None, html! {
            div.facts {
                span.muted { (say!(lang, admin::file_type)) } span { (type_words(lang, &facts.kind)) " " code.muted { (facts.kind) } }
                span.muted { (say!(lang, admin::file_size)) } span { (file_size(lang, facts.size)) }
                span.muted { (say!(lang, admin::find_workspace)) } a href={ "/admin/workspaces/" (facts.workspace) } { (facts.workspace) }
                span.muted { (say!(lang, admin::file_attached_by)) } div.row { span { (facts.author) } span.muted { (facts.created_at.absolute(lang)) } }
                span.muted { "SHA-256" } code { (facts.sha256) }
                span.muted { (say!(lang, admin::same_content)) }
                span { (match copies {
                    1 => say!(lang, admin::only_this_file).to_owned(),
                    _ => say!(lang, admin::copies, count = copies, workspaces = workspaces),
                }) }
            }
        }))
        (panel(
            say!(lang, admin::remove_file),
            Some(say!(lang, admin::remove_file_hint)),
            form(&to, html! {
                input type="hidden" name="copies" value=(copies);
                (field(
                    say!(lang, admin::reason),
                    Some(say!(lang, admin::for_audit_log)),
                    text_input("reason", refused.map_or("", |(typed, _)| typed), REASON_MAX, true, to.error),
                ))
                div.row {
                    (danger("one", say!(lang, admin::remove_this_file), true))
                    @if copies > 1 {
                        (danger("all", &say!(lang, admin::remove_copies, count = copies), false))
                    }
                }
            }),
        ))
    };
    let title = say!(lang, admin::remove_a_file);
    Ok(admin.page(title, Some(Tab::Files), content))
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
        p.notice { (say!(lang, admin::everything_that_admins_instance_did)) }
        @if list.items.is_empty() {
            (empty_state(say!(lang, admin::nothing_yet), html! {
                (say!(lang, admin::suspensions_and_bans_recorded_here))
            }))
        } @else {
            (entries(lang, &list))
        }
        @if let Some(cursor) = &list.next_cursor {
            p { a href={ "/admin/log?cursor=" (cursor) } { (say!(lang, admin::older)) } }
        }
    };
    let title = say!(lang, admin::audit_log);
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
        ("suspended", None) => say_html!(lang, activity::suspended_without_end, subject = subject),
        ("suspended", Some(until)) => say_html!(
            lang,
            activity::suspended_until,
            subject = subject,
            until = until
        ),
        ("banned", _) => say_html!(lang, activity::banned, subject = subject),
        ("reinstated", _) => say_html!(lang, activity::ended_suspension, subject = subject),
        ("read_report", _) => {
            let report = report_link(entry);
            say_html!(
                lang,
                activity::read_report_from,
                report = report,
                subject = subject
            )
        }
        ("removed_file", _) => {
            let kind = type_words(lang, entry.details["type"].as_str().unwrap_or_default());
            say_html!(
                lang,
                activity::removed_a_file,
                kind = kind,
                subject = subject
            )
        }
        ("closed_report", _) => {
            let report = report_link(entry);
            say_html!(
                lang,
                activity::dealt_with_report_from,
                report = report,
                subject = subject
            )
        }
        (other, _) => html! { (other) " " (subject) },
    };
    html! {
        (what) ": " em { (entry.reason) }
        @if entry.via == "cli" { " " (tag(say!(lang, activity::command_line))) }
    }
}
