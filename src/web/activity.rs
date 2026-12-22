use axum::extract::{Query, State};
use axum::{Router, routing::get};
use maud::{Html, html};

use super::{Cx, WebResult, board, wiki};
use crate::App;
use crate::page::{Page, PageRequest};
use crate::service::events::{self, Event, Filter};
use crate::ui::activity::{activity_item, activity_list};
use crate::ui::shell::{Nav, page_header};
use crate::ui::{Who, empty_state, live_region};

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
            p { a href=(feed_url(&cx, "activity", &filter, None)) { "Voltar ao mais recente" } }
        }
    };
    Ok(cx.page(
        "Atividade",
        Nav::Activity,
        html! { (page_header("Atividade", newest)) (content) },
    ))
}

/// The newest page of the list alone, for the live region.
async fn feed(State(app): State<App>, cx: Cx, Query(filter): Query<Filter>) -> WebResult<Html> {
    let list = load(&app, &cx, &filter, PageRequest::default()).await?;
    Ok(render(&cx, &filter, &list))
}

async fn load(app: &App, cx: &Cx, filter: &Filter, page: PageRequest) -> WebResult<Page<Event>> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let filter = filter.clone();
    Ok(app
        .call(move |app| events::list(app, &actor, &slug, &filter, &page))
        .await?)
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

fn render(cx: &Cx, filter: &Filter, list: &Page<Event>) -> Html {
    if list.items.is_empty() {
        return empty_state(
            "Nenhuma atividade",
            html! { "O que agentes e pessoas fizerem neste workspace aparece aqui na hora." },
        );
    }
    html! {
        (activity_list(html! {
            @for event in &list.items {
                (activity_item(event.id, who(event), describe(cx.slug(), event), event.created_at))
            }
        }))
        @if let Some(cursor) = &list.next_cursor {
            p { a href=(feed_url(cx, "activity", filter, Some(cursor))) { "Mais antigas" } }
        }
    }
}

/// Whose avatar and name an event shows.
pub fn who(event: &Event) -> Who<'_> {
    match event.actor.kind.as_str() {
        "user" => Who::Human(&event.actor.name),
        "agent" => Who::Agent(&event.actor.name),
        _ => Who::System,
    }
}

/// What happened, continuing "<name> …". Each module describes its own events; one nobody
/// describes still shows, by its raw names.
fn describe(ws: &str, event: &Event) -> Html {
    board::describe(ws, event)
        .or_else(|| wiki::describe(ws, event))
        .or_else(|| describe_admin(event))
        .unwrap_or_else(|| html! { (event.subject.kind) ": " (event.verb) })
}

/// A stored role in the words of the UI.
fn role_label(role: &str) -> &str {
    match role {
        "admin" => "admin",
        "member" => "membro",
        "viewer" => "leitor",
        other => other,
    }
}

fn describe_admin(event: &Event) -> Option<Html> {
    let text = |key: &str| event.payload[key].as_str().unwrap_or("?");
    let role = |key: &str| role_label(text(key));
    Some(match (event.subject.kind.as_str(), event.verb.as_str()) {
        ("workspace", "created") => html! { "criou o workspace " em { (text("name")) } },
        ("workspace", "renamed") => {
            html! { "renomeou o workspace de " em { (text("from")) } " para " em { (text("name")) } }
        }
        ("member", "added") => {
            html! { "adicionou " em { (text("name")) } " como " (role("role")) }
        }
        ("member", "removed") => html! { "removeu " em { (text("name")) } " do workspace" },
        ("agent", "created") => {
            html! { "criou o agente " em { (text("name")) } " como " (role("role")) }
        }
        ("agent", "deactivated") => html! { "desativou o agente " em { (text("name")) } },
        ("member" | "agent", "role_changed") => {
            html! { "mudou o papel de " em { (text("name")) } " de " (role("from")) " para " (role("role")) }
        }
        ("token", "created") => {
            html! { "criou o token " em { (text("label")) } " para " em { (text("agent")) } }
        }
        ("token", "revoked") => {
            html! { "revogou o token " em { (text("label")) } " de " em { (text("agent")) } }
        }
        _ => return None,
    })
}
