use axum::extract::{Query, State};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use std::collections::HashMap;

use super::{Cx, View, WebResult, board, canvas, projects, wiki};
use crate::page::{MAX_LIMIT, Page, PageRequest};
use crate::service::board::{boards, comments};
use crate::service::events::{self, Event, EventActor, Filter};
use crate::service::search::Snippet;
use crate::texts::{say, say_html};
use crate::ui::activity::{activity_item, day, whose_activity};
use crate::ui::projects::{of_project, project_tabs};
use crate::ui::shell::{Nav, page_header_with};
use crate::ui::{Author, Who, empty_state, live_region};
use crate::{App, Language, Result};

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/activity", get(show))
        .route("/w/{ws}/activity/feed", get(feed))
}

async fn show(
    State(app): State<App>,
    cx: Cx,
    Query(filter): Query<Filter>,
    Query(page): Query<PageRequest>,
) -> WebResult<Html> {
    let newest = page.cursor.is_none();
    let project = match &filter.project {
        Some(project) => Some(cx.project(project)?),
        None => None,
    };
    let list = load(&app, &cx, &filter, page).await?;
    let content = render(&cx, &filter, &list);
    let content = if newest {
        let oldest = list.events.items.last().map(|event| event.id.to_string());
        // By the project's id, which stays when it gets another slug.
        let live = Filter {
            project: project.map(|project| project.id.clone()),
            ..filter.clone()
        };
        let url = feed_url(&cx, "activity/feed", &live, ("oldest", oldest.as_deref()));
        live_region(&url, &[], content)
    } else {
        // An older page does not change.
        html! {
            (content)
            p.older { a href=(feed_url(&cx, "activity", &filter, NEWEST)) { (back_to_latest(cx.lang)) } }
        }
    };
    let whose = whose(&app, &cx, &filter).await?;
    let title = match &whose {
        Some(EventActor { name, .. }) => say!(cx.lang, activity::activity_of, name = name),
        None => say!(cx.lang, activity::title).to_owned(),
    };
    let all = html! {
        @if filter.actor.is_some() || filter.subject_type.is_some() || filter.subject_id.is_some() {
            a.action href=(cx.path("activity")) { (say!(cx.lang, activity::all_activity)) }
        }
    };
    let of = |project: Option<&str>| {
        let filter = Filter {
            project: project.map(str::to_owned),
            ..filter.clone()
        };
        feed_url(&cx, "activity", &filter, NEWEST)
    };
    let view = View {
        project,
        filter: Some(&of),
        ..View::new(&title, Nav::Activity)
    };
    Ok(cx.show(
        &view,
        html! {
            @match &whose {
                Some(actor) => (whose_activity(cx.lang, author(cx.slug(), actor).who, &title, newest, all)),
                None => (page_header_with(cx.lang, &title, newest, all)),
            }
            @if cx.has_several() { (project_tabs(cx.lang, cx.projects(), project, &of)) }
            (content)
        },
    ))
}

/// Who the page is about, if it is about someone.
async fn whose(app: &App, cx: &Cx, filter: &Filter) -> WebResult<Option<EventActor>> {
    let Some(id) = filter.actor.clone() else {
        return Ok(None);
    };
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    Ok(app
        .call(move |app| events::find_actor(app, &actor, &slug, &id))
        .await?)
}

#[derive(Deserialize)]
struct Shown {
    /// The last event that the page had when it was opened, by id.
    oldest: Option<i64>,
}

/// The newest page of the list alone, for the live region. A longer one once more arrived than fits, or what somebody
/// is reading down there would leave the page.
async fn feed(
    State(app): State<App>,
    cx: Cx,
    Query(filter): Query<Filter>,
    Query(shown): Query<Shown>,
) -> WebResult<Html> {
    let mut list = load(&app, &cx, &filter, PageRequest::default()).await?;
    let last = list.events.items.last().map(|event| event.id);
    if list.events.next_cursor.is_some() && shown.oldest < last && shown.oldest.is_some() {
        let longer = PageRequest {
            limit: Some(MAX_LIMIT),
            cursor: None,
        };
        list = load(&app, &cx, &filter, longer).await?;
    }
    Ok(render(&cx, &filter, &list))
}

/// A page of events, and how the comments they tell of begin.
struct Loaded {
    events: Page<Event>,
    quotes: HashMap<String, Snippet>,
    columns: board::Columns,
}

async fn load(app: &App, cx: &Cx, filter: &Filter, page: PageRequest) -> WebResult<Loaded> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let filter = filter.clone();
    Ok(app
        .call(move |app| -> Result<_> {
            let events = events::list_joined(app, &actor, &slug, &filter, &page)?;
            let ids: Vec<&str> = events.items.iter().filter_map(comment_id).collect();
            let quotes = comments::openings(app, &actor, &slug, &ids)?;
            let columns = boards::kinds(app, &actor, &slug)?;
            Ok(Loaded {
                events,
                quotes,
                columns,
            })
        })
        .await?)
}

/// The comment that an event is about, if it is about one.
fn comment_id(event: &Event) -> Option<&str> {
    event.payload["comment_id"].as_str()
}

/// How many files an event tells of, if they are several: see `events::list_joined`.
pub(super) fn file_count(event: &Event) -> Option<u64> {
    event.payload["count"].as_u64()
}

/// The first of their names.
pub(super) fn files_joined(event: &Event) -> Option<Snippet> {
    let count = file_count(event)?;
    let names = event.payload["files"].as_array()?;
    let mut said: Vec<&str> = names.iter().filter_map(|name| name.as_str()).collect();
    if count > said.len() as u64 {
        said.push("…");
    }
    Some(Snippet::beginning(&said.join(", "), &[]))
}

/// Without a cursor.
const NEWEST: (&str, Option<&str>) = ("cursor", None);

/// `more` is one more parameter, if it has a value.
fn feed_url(cx: &Cx, path: &str, filter: &Filter, more: (&str, Option<&str>)) -> String {
    let query: Vec<(&str, &str)> = [
        ("project", filter.project.as_deref()),
        ("actor", filter.actor.as_deref()),
        ("subject_type", filter.subject_type.as_deref()),
        ("subject_id", filter.subject_id.as_deref()),
        more,
    ]
    .into_iter()
    .filter_map(|(name, value)| Some((name, value?)))
    .collect();
    let query = serde_urlencoded::to_string(query).unwrap_or_default();
    let separator = if query.is_empty() { "" } else { "?" };
    format!("{}{separator}{query}", cx.path(path))
}

fn render(cx: &Cx, filter: &Filter, loaded: &Loaded) -> Html {
    let lang = cx.lang;
    let list = &loaded.events;
    if list.items.is_empty() {
        return empty_state(
            say!(lang, activity::empty),
            html! {
                (say!(lang, activity::empty_hint))
            },
        );
    }
    let days = list
        .items
        .chunk_by(|a, b| a.created_at.day() == b.created_at.day());
    html! {
        @for events in days {
            (day(lang, events[0].created_at, html! {
                @for event in events {
                    @let names = files_joined(event);
                    @let quote = comment_id(event).and_then(|id| loaded.quotes.get(id)).or(names.as_ref());
                    @let what = describe(lang, cx.slug(), &loaded.columns, event);
                    // The sentence names a project itself, if it is about one.
                    @let project = event.project.as_ref().filter(|project| !project.alone && event.subject.kind != "project");
                    @let what = html! { (what) @if let Some(project) = project { " " (of_project(lang, &project.name)) } };
                    (activity_item(lang, event.id, &by(cx.slug(), event), what, quote, event.created_at))
                }
            }))
        }
        @if let Some(cursor) = &list.next_cursor {
            p.older { a href=(feed_url(cx, "activity", filter, ("cursor", Some(cursor)))) { (older(lang)) } }
        }
    }
}

/// From an older page of a list to its first.
pub fn back_to_latest(lang: Language) -> &'static str {
    say!(lang, activity::back_to_latest)
}

/// To the next page of a list.
pub fn older(lang: Language) -> &'static str {
    say!(lang, activity::older)
}

/// All that someone did in the workspace.
pub fn path_of(ws: &str, id: &str) -> String {
    format!("/w/{ws}/activity?actor={id}")
}

/// Whose avatar and name an event shows.
pub fn by<'a>(ws: &str, event: &'a Event) -> Author<'a> {
    author(ws, &event.actor)
}

/// The same, for whatever else has an `EventActor`.
pub fn author<'a>(ws: &str, actor: &'a EventActor) -> Author<'a> {
    let who = match actor.kind.as_str() {
        "user" => Who::Human(&actor.name),
        "agent" => Who::Agent(&actor.name),
        _ => Who::System,
    };
    Author {
        who,
        href: actor.id.as_ref().map(|id| path_of(ws, id)),
    }
}

/// Someone named inside a sentence. Without a link if the event does not tell their id.
pub fn named(ws: &str, name: &str, id: Option<&str>) -> Html {
    html! {
        em { @if let Some(id) = id { a.who href=(path_of(ws, id)) { (name) } } @else { (name) } }
    }
}

/// What happened, continuing "<name> …". Each module describes its own events; one nobody
/// describes still shows, by its raw names.
///
/// A sentence is written whole in each language: they differ in order, gender and prepositions.
fn describe(lang: Language, ws: &str, columns: &board::Columns, event: &Event) -> Html {
    board::describe(lang, ws, columns, event)
        .or_else(|| wiki::describe(lang, ws, event))
        .or_else(|| canvas::describe(lang, ws, event))
        .or_else(|| projects::describe(lang, event))
        .or_else(|| describe_admin(lang, ws, event))
        .unwrap_or_else(|| html! { (event.subject.kind) ": " (event.verb) })
}

/// A stored role in the words of the UI.
pub fn role_label(lang: Language, role: &str) -> &str {
    match role {
        "admin" => say!(lang, activity::role_admin),
        "member" => say!(lang, activity::role_member),
        "viewer" => say!(lang, activity::role_viewer),
        other => other,
    }
}

fn describe_admin(lang: Language, ws: &str, event: &Event) -> Option<Html> {
    let text = |key: &str| event.payload[key].as_str().unwrap_or("?");
    let em = |key: &str| html! { em { (text(key)) } };
    let role = |key: &str| role_label(lang, text(key));
    let name = match event.subject.kind.as_str() {
        "member" | "agent" => named(ws, text("name"), Some(&event.subject.id)),
        _ => em("name"),
    };
    let agent = named(ws, text("agent"), event.payload["agent_id"].as_str());
    Some(match (event.subject.kind.as_str(), event.verb.as_str()) {
        ("workspace", "created") => say_html!(lang, activity::created_workspace, name = name),
        ("workspace", "renamed") => say_html!(
            lang,
            activity::renamed_workspace_from_to,
            from = em("from"),
            name = name
        ),
        ("member", "added") => say_html!(
            lang,
            activity::added_member,
            name = name,
            role = role("role")
        ),
        ("member", "removed") => {
            let agents = event.payload["agents"].as_array().into_iter().flatten();
            let agents: Vec<&str> = agents.filter_map(|name| name.as_str()).collect();
            let names = html! { em { (agents.join(", ")) } };
            if agents.is_empty() {
                say_html!(lang, activity::removed_member, name = name)
            } else {
                say_html!(
                    lang,
                    activity::removed_member_and_tokens,
                    name = name,
                    agents = names
                )
            }
        }
        ("agent", "created") => say_html!(
            lang,
            activity::created_agent,
            name = name,
            role = role("role")
        ),
        ("agent", "connected") => {
            say_html!(lang, activity::connected_with_token, label = em("label"))
        }
        ("agent", "deactivated") => say_html!(lang, activity::deactivated_agent, name = name),
        ("member" | "agent", "role_changed") => say_html!(
            lang,
            activity::changed_role,
            name = name,
            from = role("from"),
            to = role("role")
        ),
        ("token", "created") => say_html!(
            lang,
            activity::created_token_for,
            label = em("label"),
            agent = agent
        ),
        ("token", "revoked") => match event.payload["ended_by"].as_str() {
            Some("code") => say_html!(
                lang,
                activity::connected_with_code_ending_token,
                label = em("label")
            ),
            Some("new") => say_html!(
                lang,
                activity::made_new_way_ending_token,
                agent = agent,
                label = em("label")
            ),
            _ => say_html!(
                lang,
                activity::revoked_token,
                label = em("label"),
                agent = agent
            ),
        },
        _ => return None,
    })
}
