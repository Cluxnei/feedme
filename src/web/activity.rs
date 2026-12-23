use axum::extract::{Query, State};
use axum::{Router, routing::get};
use maud::{Html, html};

use std::collections::HashMap;

use super::{Cx, WebResult, board, wiki};
use crate::page::{Page, PageRequest};
use crate::service::board::comments;
use crate::service::events::{self, Event, EventActor, Filter};
use crate::ui::activity::{activity_item, activity_list};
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
    let list = load(&app, &cx, &filter, page).await?;
    let content = render(&cx, &filter, &list);
    let content = if newest {
        live_region(&feed_url(&cx, "activity/feed", &filter, None), &[], content)
    } else {
        // An older page does not change.
        html! {
            (content)
            p { a href=(feed_url(&cx, "activity", &filter, None)) { (back_to_latest(cx.lang)) } }
        }
    };
    let whose = whose(&app, &cx, &filter).await?;
    let title = match &whose {
        Some(EventActor { name, .. }) => cx.lang.pick(
            format!("Activity of {name}"),
            format!("Atividade de {name}"),
        ),
        None => cx.lang.pick("Activity", "Atividade").to_owned(),
    };
    let all = html! {
        @if filter.actor.is_some() || filter.subject_type.is_some() || filter.subject_id.is_some() {
            a.action href=(cx.path("activity")) { (cx.lang.pick("All activity", "Toda a atividade")) }
        }
    };
    Ok(cx.page(
        &title,
        Nav::Activity,
        html! { (page_header_with(cx.lang, &title, newest, all)) (content) },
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

/// The newest page of the list alone, for the live region.
async fn feed(State(app): State<App>, cx: Cx, Query(filter): Query<Filter>) -> WebResult<Html> {
    let list = load(&app, &cx, &filter, PageRequest::default()).await?;
    Ok(render(&cx, &filter, &list))
}

/// A page of events, and how the comments they tell of begin.
struct Loaded {
    events: Page<Event>,
    quotes: HashMap<String, String>,
}

async fn load(app: &App, cx: &Cx, filter: &Filter, page: PageRequest) -> WebResult<Loaded> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let filter = filter.clone();
    Ok(app
        .call(move |app| -> Result<_> {
            let events = events::list_joined(app, &actor, &slug, &filter, &page)?;
            let ids: Vec<&str> = events.items.iter().filter_map(comment_id).collect();
            let quotes = comments::openings(app, &actor, &slug, &ids)?;
            Ok(Loaded { events, quotes })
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
pub(super) fn files_joined(event: &Event) -> Option<String> {
    let count = file_count(event)?;
    let names = event.payload["files"].as_array()?;
    let mut said: Vec<&str> = names.iter().filter_map(|name| name.as_str()).collect();
    if count > said.len() as u64 {
        said.push("…");
    }
    Some(said.join(", "))
}

fn feed_url(cx: &Cx, path: &str, filter: &Filter, cursor: Option<&str>) -> String {
    let query: Vec<(&str, &str)> = [
        ("actor", filter.actor.as_deref()),
        ("subject_type", filter.subject_type.as_deref()),
        ("subject_id", filter.subject_id.as_deref()),
        ("cursor", cursor),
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
            lang.pick("No activity", "Nenhuma atividade"),
            html! {
                (lang.pick(
                    "What agents and humans do in this workspace appears here as it happens.",
                    "O que agentes e pessoas fizerem neste workspace aparece aqui na hora.",
                ))
            },
        );
    }
    html! {
        (activity_list(html! {
            @for event in &list.items {
                @let names = files_joined(event);
                @let quote = comment_id(event).and_then(|id| loaded.quotes.get(id)).or(names.as_ref());
                @let what = describe(lang, cx.slug(), event);
                (activity_item(lang, event.id, &by(cx.slug(), event), what, quote.map(String::as_str), event.created_at))
            }
        }))
        @if let Some(cursor) = &list.next_cursor {
            p { a href=(feed_url(cx, "activity", filter, Some(cursor))) { (older(lang)) } }
        }
    }
}

/// From an older page of a list to its first.
pub fn back_to_latest(lang: Language) -> &'static str {
    lang.pick("Back to the latest", "Voltar ao mais recente")
}

/// To the next page of a list.
pub fn older(lang: Language) -> &'static str {
    lang.pick("Older", "Mais antigas")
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
fn describe(lang: Language, ws: &str, event: &Event) -> Html {
    board::describe(lang, ws, event)
        .or_else(|| wiki::describe(lang, ws, event))
        .or_else(|| describe_admin(lang, ws, event))
        .unwrap_or_else(|| html! { (event.subject.kind) ": " (event.verb) })
}

/// A stored role in the words of the UI.
pub fn role_label(lang: Language, role: &str) -> &str {
    match role {
        "admin" => lang.pick("admin", "admin"),
        "member" => lang.pick("member", "membro"),
        "viewer" => lang.pick("viewer", "leitor"),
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
        ("workspace", "created") => lang.pick(
            html! { "created the workspace " (name) },
            html! { "criou o workspace " (name) },
        ),
        ("workspace", "renamed") => lang.pick(
            html! { "renamed the workspace from " (em("from")) " to " (name) },
            html! { "renomeou o workspace de " (em("from")) " para " (name) },
        ),
        ("member", "added") => lang.pick(
            html! { "added " (name) " as " (role("role")) },
            html! { "adicionou " (name) " como " (role("role")) },
        ),
        ("member", "removed") => {
            let agents = event.payload["agents"].as_array().into_iter().flatten();
            let agents: Vec<&str> = agents.filter_map(|name| name.as_str()).collect();
            let names = html! { em { (agents.join(", ")) } };
            lang.pick(
                html! {
                    "removed " (name) " from the workspace"
                    @if !agents.is_empty() { ", which revoked the tokens of " (names) }
                },
                html! {
                    "removeu " (name) " do workspace"
                    @if !agents.is_empty() { ", o que revogou os tokens de " (names) }
                },
            )
        }
        ("agent", "created") => lang.pick(
            html! { "created the agent " (name) " as " (role("role")) },
            html! { "criou o agente " (name) " como " (role("role")) },
        ),
        ("agent", "connected") => lang.pick(
            html! { "connected, with the token " (em("label")) },
            html! { "se conectou, com o token " (em("label")) },
        ),
        ("agent", "deactivated") => lang.pick(
            html! { "deactivated the agent " (name) },
            html! { "desativou o agente " (name) },
        ),
        ("member" | "agent", "role_changed") => lang.pick(
            html! { "changed the role of " (name) " from " (role("from")) " to " (role("role")) },
            html! { "mudou o papel de " (name) " de " (role("from")) " para " (role("role")) },
        ),
        ("token", "created") => lang.pick(
            html! { "created the token " (em("label")) " for " (agent) },
            html! { "criou o token " (em("label")) " para " (agent) },
        ),
        ("token", "revoked") => lang.pick(
            html! { "revoked the token " (em("label")) " of " (agent) },
            html! { "revogou o token " (em("label")) " de " (agent) },
        ),
        _ => return None,
    })
}
