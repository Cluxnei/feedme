//! The projects of a workspace: everybody in it reads which there are, and admins change them. Every change is a plain
//! form posted to this same page, which shows a refusal beside what it is about.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::{CsrfForm, Cx, WebResult};
use crate::service::board::boards::{self, PREFIX_MAX};
use crate::service::events::Event;
use crate::service::projects::{
    self, MOST, NAME_MAX, NewProject, Project, ProjectPatch, ProjectRef, Refusal,
};
use crate::texts::{say, say_html};
use crate::ui::form::{
    Form, Refused, beside, checked, danger, field, focused_note, form, name_input, name_input_with,
    panel, refusal, submit, submit_one, text_input, text_input_with,
};
use crate::ui::shell::{Nav, page_header};
use crate::ui::tag;
use crate::{App, Error, Language, Result};

/// Of a slug: `service::check_handle`.
const SLUG_MAX: usize = 32;

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/projects", get(show).post(change))
        .route("/w/{ws}/p/{project}", get(open))
}

pub(super) fn path(cx: &Cx) -> String {
    cx.path("projects")
}

/// The address of a project without a place in it.
async fn open(cx: Cx) -> Redirect {
    Redirect::temporary(&cx.place(cx.asked_or_first(), "board"))
}

/// What a form asks for, by the button that sent it. A project is given by its id.
#[derive(Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Change {
    CreateProject {
        name: String,
        /// Made from the name if empty.
        prefix: String,
    },
    RenameProject {
        project: String,
        name: String,
    },
    SetSlug {
        project: String,
        slug: String,
    },
    SetPrefix {
        project: String,
        prefix: String,
    },
    ArchiveProject {
        project: String,
    },
    RestoreProject {
        project: String,
    },
}

impl Change {
    /// The one that it changes.
    fn project(&self) -> Option<&str> {
        match self {
            Self::CreateProject { .. } => None,
            Self::RenameProject { project, .. }
            | Self::SetSlug { project, .. }
            | Self::SetPrefix { project, .. }
            | Self::ArchiveProject { project }
            | Self::RestoreProject { project } => Some(project),
        }
    }

    fn done(&self) -> &'static str {
        match self {
            Self::CreateProject { .. } => "created",
            Self::RenameProject { .. } => "renamed",
            Self::SetSlug { .. } => "slug",
            Self::SetPrefix { .. } => "prefix",
            Self::ArchiveProject { .. } => "archived",
            Self::RestoreProject { .. } => "restored",
        }
    }
}

struct Rejected {
    /// What it is about, if that is a field of the form.
    field: Option<&'static str>,
    change: Change,
    message: String,
}

/// What was just done, for the focus to be there on the next page.
#[derive(Default, Deserialize)]
struct After {
    /// `Change::done`.
    done: Option<String>,
    /// The id of the project it was done to.
    project: Option<String>,
}

impl After {
    fn is(&self, project: &Project, done: &str) -> bool {
        self.project.as_deref() == Some(&project.id) && self.done.as_deref() == Some(done)
    }
}

async fn show(State(app): State<App>, cx: Cx, Query(after): Query<After>) -> WebResult<Html> {
    page(&app, &cx, &after, None).await
}

async fn change(
    State(app): State<App>,
    cx: Cx,
    CsrfForm(change): CsrfForm<Change>,
) -> WebResult<Response> {
    let done = {
        let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
        let change = change.clone();
        app.call(move |app| -> Result<String> {
            let update =
                |project: &str, patch| projects::update(app, &actor, &slug, project, patch);
            let archive = |project: &str, archived| {
                let patch = ProjectPatch {
                    archived: Some(archived),
                    ..ProjectPatch::default()
                };
                update(project, patch)
            };
            Ok(match change {
                Change::CreateProject { name, prefix } => {
                    let prefix = prefix.trim();
                    let new = NewProject {
                        name,
                        slug: None,
                        card_prefix: (!prefix.is_empty()).then(|| prefix.to_owned()),
                    };
                    projects::create(app, &actor, &slug, new)?.id
                }
                Change::RenameProject { project, name } => {
                    let patch = ProjectPatch {
                        name: Some(name),
                        ..ProjectPatch::default()
                    };
                    update(&project, patch)?.id
                }
                Change::SetSlug {
                    project,
                    slug: wanted,
                } => {
                    let patch = ProjectPatch {
                        slug: Some(wanted.trim().to_owned()),
                        ..ProjectPatch::default()
                    };
                    update(&project, patch)?.id
                }
                Change::SetPrefix { project, prefix } => {
                    boards::set_card_prefix_of(app, &actor, &slug, Some(&project), &prefix)?;
                    project
                }
                Change::ArchiveProject { project } => archive(&project, true)?.id,
                Change::RestoreProject { project } => archive(&project, false)?.id,
            })
        })
        .await
    };
    let error = match done {
        Ok(project) => {
            let to = format!("{}?done={}&project={project}", path(&cx), change.done());
            return Ok(Redirect::to(&to).into_response());
        }
        Err(error) => error,
    };
    let Some((message, field)) = explain(cx.lang, &error) else {
        return Err(error.into());
    };
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::CONFLICT);
    let refused = Rejected {
        field,
        change,
        message,
    };
    let page = page(&app, &cx, &After::default(), Some(refused)).await?;
    Ok((status, page).into_response())
}

/// What went wrong and what to do, with the field that it is about, if any. None for what is not about the form.
fn explain(lang: Language, error: &Error) -> Option<(String, Option<&'static str>)> {
    Some(match error {
        Error::Invalid { field: "name", .. } => {
            let words = say!(lang, projects::write_name, max = NAME_MAX);
            (words, Some("name"))
        }
        Error::Invalid { field: "slug", .. } => {
            let words = say!(lang, projects::write_slug, max = SLUG_MAX);
            (words, Some("slug"))
        }
        Error::Invalid {
            field: "prefix" | "card_prefix",
            ..
        } => {
            let words = say!(lang, projects::write_prefix, max = PREFIX_MAX);
            (words, Some("prefix"))
        }
        Error::Project(refusal) => why(lang, refusal),
        _ => return None,
    })
}

/// Why a project, or something in one, stays as it is, and what a person can do about it. With the field of a form here
/// or in a board's settings that it is about, if any.
pub(super) fn why(lang: Language, refusal: &Refusal) -> (String, Option<&'static str>) {
    match refusal {
        Refusal::WhichProject { .. } => {
            (say!(lang, projects::say_which).to_owned(), Some("project"))
        }
        Refusal::WhichBoard(_) => (say!(lang, projects::several_boards).to_owned(), None),
        Refusal::Elsewhere { project, .. } => {
            (say!(lang, projects::is_elsewhere, project = project), None)
        }
        Refusal::SlugTaken => (say!(lang, projects::slug_taken).to_owned(), Some("slug")),
        Refusal::PrefixTaken { prefix, project } => {
            let words = say!(
                lang,
                projects::prefix_taken,
                prefix = prefix,
                project = project
            );
            (words, Some("prefix"))
        }
        Refusal::OnlyProject => (say!(lang, projects::only_project).to_owned(), None),
        Refusal::OnlyBoard(project) => (say!(lang, projects::only_board, project = project), None),
        Refusal::CardsClaimed(keys) => {
            let keys = keys.join(", ");
            (say!(lang, projects::agents_working, cards = keys), None)
        }
        Refusal::Archived(project) => (say!(lang, projects::is_archived, project = project), None),
        Refusal::TooMany => (say!(lang, projects::too_many, most = MOST), None),
    }
}

async fn page(app: &App, cx: &Cx, after: &After, refused: Option<Rejected>) -> WebResult<Html> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let (active, archived) = app
        .call(move |app| -> Result<_> {
            Ok((
                projects::list(app, &actor, &slug, false)?,
                projects::list(app, &actor, &slug, true)?,
            ))
        })
        .await?;
    let lang = cx.lang;
    let title = say!(lang, projects::projects);
    let content = html! {
        (page_header(lang, title, false))
        @if boards::may_manage(&cx.access) {
            (managed(cx, &active, &archived, after, refused.as_ref()))
        } @else {
            p.notice { (say!(lang, projects::what_they_are)) }
            ul.items.projects { @for project in active.iter().chain(&archived) { li { (row(cx, project)) } } }
        }
    };
    Ok(cx.page(title, Nav::Board, content))
}

/// What there is to know of a project, and the way to its board.
fn row(cx: &Cx, project: &Project) -> Html {
    html! {
        div.row {
            a href=(board_of(cx, project)) { (project.name) }
            code.muted { (project.slug) }
            span.key { (project.card_prefix) }
            @if project.archived_at.is_some() { (tag(say!(cx.lang, projects::tag_archived))) }
        }
    }
}

fn board_of(cx: &Cx, project: &Project) -> String {
    let project = cx
        .project(&project.id)
        .map(|project| cx.place(project, "board"));
    // It was made while this page was.
    project.unwrap_or_else(|_| cx.path("board"))
}

fn managed(
    cx: &Cx,
    active: &[Project],
    archived: &[Project],
    after: &After,
    refused: Option<&Rejected>,
) -> Html {
    let lang = cx.lang;
    let here = path(cx);
    let said = refused.map(|refused| Refused {
        message: &refused.message,
        field: refused.field,
    });
    let change = refused.map(|refused| &refused.change);
    // About a project that somebody archived in the meantime: its form is not there to say it.
    let astray = change
        .and_then(Change::project)
        .is_some_and(|id| !active.iter().any(|project| project.id == id));
    // The refusal is for one form of the page, and in it for the field that it is about.
    let post = |content: &dyn Fn(Option<Refused>) -> Html, is_this: &dyn Fn(&Change) -> bool| {
        let error = said.filter(|_| !astray && change.is_some_and(is_this));
        let to = Form {
            to: &here,
            csrf: &cx.session.csrf,
            error,
        };
        form(&to, content(error))
    };
    html! {
        @if let Some(refused) = said.filter(|_| astray) { (refusal(refused.message)) }
        p.notice { (say!(lang, projects::what_they_are)) " " (say!(lang, projects::what_changes_do)) }
        @for project in active {
            (panel(&project.name, None, one(cx, project, after, change, &post)))
        }
        (panel(
            say!(lang, projects::new_project),
            Some(say!(lang, projects::starts_with_board)),
            post(&|refused| new_project(lang, change, refused), &|change| matches!(change, Change::CreateProject { .. })),
        ))
        @if !archived.is_empty() {
            (panel(say!(lang, projects::archived_projects), Some(say!(lang, projects::archived_can_be_read)), html! {
                @for project in archived.iter().filter(|project| after.is(project, "archived")) {
                    (focused_note(say_html!(lang, projects::was_archived, name = strong(project))))
                }
                ul.items.projects {
                    @for project in archived {
                        li {
                            (row(cx, project))
                            (post(&|_| html! {
                                input type="hidden" name="project" value=(project.id);
                                (submit_one("restore_project", say!(lang, projects::restore), &say!(lang, projects::restore_project, name = project.name)))
                            }, &|_| false))
                        }
                    }
                }
            }))
        }
    }
}

fn strong(project: &Project) -> Html {
    html! { strong { (project.name) } }
}

type Post<'a> = dyn Fn(&dyn Fn(Option<Refused>) -> Html, &dyn Fn(&Change) -> bool) -> Html + 'a;

/// A label over its field, the button beside that, and a refusal under both.
fn line(
    hidden: &Html,
    refused: Option<Refused>,
    about: &str,
    label: &str,
    input: Html,
    button: Html,
) -> Html {
    html! {
        (hidden)
        div.row.beside { (field(label, None, input)) (button) }
        (beside(refused, about))
    }
}

/// The forms of a project that is in use: one for each thing that changes.
fn one(cx: &Cx, project: &Project, after: &After, change: Option<&Change>, post: &Post) -> Html {
    let lang = cx.lang;
    let name = project.name.as_str();
    let hidden = html! { input type="hidden" name="project" value=(project.id); };
    let is_mine = |change: &Change| change.project() == Some(&project.id);
    let mine = change.filter(|change| is_mine(change));
    let change_words = say!(lang, projects::change);
    html! {
        div.project role="group" aria-label=(name) {
            @if after.is(project, "created") {
                @let key = format!("{}-1", project.card_prefix);
                (focused_note(say_html!(lang, projects::was_created, name = strong(project), key = html! { span.key { (key) } })))
            }
            @if after.is(project, "restored") {
                (focused_note(say_html!(lang, projects::was_restored, name = strong(project))))
            }
            (post(&|refused| {
                let typed = match mine { Some(Change::RenameProject { name, .. }) => name, _ => name };
                line(
                    &hidden,
                    refused,
                    "name",
                    say!(lang, projects::name),
                    name_input_with(None, typed, NAME_MAX, refused, after.is(project, "renamed")),
                    submit_one("rename_project", say!(lang, projects::rename), &say!(lang, projects::rename_project, name = name)),
                )
            }, &|change| is_mine(change) && matches!(change, Change::RenameProject { .. })))
            (post(&|refused| {
                let typed = match mine { Some(Change::SetSlug { slug, .. }) => slug, _ => &project.slug };
                line(
                    &hidden,
                    refused,
                    "slug",
                    say!(lang, projects::slug),
                    text_input_with("slug", typed, SLUG_MAX, true, refused, after.is(project, "slug")),
                    submit_one("set_slug", change_words, &say!(lang, projects::change_slug, name = name)),
                )
            }, &|change| is_mine(change) && matches!(change, Change::SetSlug { .. })))
            (post(&|refused| {
                let typed = match mine { Some(Change::SetPrefix { prefix, .. }) => prefix, _ => &project.card_prefix };
                line(
                    &hidden,
                    refused,
                    "prefix",
                    say!(lang, projects::prefix),
                    text_input_with("prefix", typed, PREFIX_MAX, true, refused, after.is(project, "prefix")),
                    submit_one("set_prefix", change_words, &say!(lang, projects::change_prefix, name = name)),
                )
            }, &|change| is_mine(change) && matches!(change, Change::SetPrefix { .. })))
            (post(&|_| html! {
                (hidden)
                div.row {
                    (danger("archive_project", say!(lang, projects::archive), false))
                    a.end href=(board_of(cx, project)) { (say!(lang, projects::open_board)) }
                }
            }, &|change| is_mine(change) && matches!(change, Change::ArchiveProject { .. })))
        }
    }
}

fn new_project(lang: Language, change: Option<&Change>, refused: Option<Refused>) -> Html {
    let (name, prefix) = match change {
        Some(Change::CreateProject { name, prefix }) => (name.as_str(), prefix.as_str()),
        _ => ("", ""),
    };
    html! {
        (checked(refused, "name", field(
            say!(lang, projects::name),
            None,
            name_input(None, name, NAME_MAX, refused),
        )))
        (checked(refused, "prefix", field(
            say!(lang, projects::prefix),
            Some(say!(lang, projects::made_from_name)),
            text_input("prefix", prefix, PREFIX_MAX, false, refused),
        )))
        (submit("create_project", say!(lang, projects::create_project), true))
    }
}

/// The other projects that a board can go to, for a `select`.
pub(super) fn others<'a>(cx: &'a Cx, from: &ProjectRef) -> Vec<(&'a str, &'a str)> {
    cx.projects()
        .iter()
        .filter(|project| !project.archived && project.id != from.id)
        .map(|project| (project.id.as_str(), project.name.as_str()))
        .collect()
}

/// The events of projects in the activity feed, continuing "<name> …". None if not one.
pub fn describe(lang: Language, event: &Event) -> Option<Html> {
    if event.subject.kind != "project" {
        return None;
    }
    let em = |key: &str| html! { em { (event.payload[key].as_str().unwrap_or("?")) } };
    let (name, from) = (em("name"), em("from"));
    Some(match event.verb.as_str() {
        "created" => say_html!(lang, activity::created_project, name = name),
        "renamed" => say_html!(lang, activity::renamed_project, from = from, name = name),
        "slug_changed" => say_html!(
            lang,
            activity::changed_slug_of_project,
            name = name,
            from = from,
            to = em("to")
        ),
        "card_prefix_changed" => say_html!(
            lang,
            activity::changed_prefix_of_project,
            name = name,
            from = from,
            prefix = em("prefix")
        ),
        "archived" => say_html!(lang, activity::archived_project, name = name),
        "restored" => say_html!(lang, activity::restored_project, name = name),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_is_worded_in_both_languages() {
        let all = [
            Refusal::WhichProject {
                projects: Vec::new(),
                boards: Vec::new(),
            },
            Refusal::WhichBoard(Vec::new()),
            Refusal::Elsewhere {
                what: "board",
                project: "site".into(),
            },
            Refusal::SlugTaken,
            Refusal::PrefixTaken {
                prefix: "SIT".into(),
                project: "site".into(),
            },
            Refusal::OnlyProject,
            Refusal::OnlyBoard("site".into()),
            Refusal::CardsClaimed(vec!["SIT-1".into(), "SIT-2".into()]),
            Refusal::Archived("site".into()),
            Refusal::TooMany,
        ];
        let mut said = std::collections::HashSet::new();
        for refusal in &all {
            let told = refusal.to_string();
            for lang in [Language::English, Language::Portuguese] {
                let (words, _) = why(lang, refusal);
                assert_ne!(words, told);
                assert!(words.ends_with('.'), "{words}");
                assert!(said.insert(words.clone()), "{words} is said twice");
                for name in ["site", "SIT"] {
                    // Where the service names something, so do these.
                    let named =
                        told.contains(name) && !matches!(refusal, Refusal::Elsewhere { .. });
                    assert!(!named || words.contains(name), "{words}");
                }
            }
        }
    }
}
