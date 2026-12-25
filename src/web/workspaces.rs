use axum::extract::{Path, Query, State};
use axum::response::Redirect;
use maud::{Html, html};
use serde::Deserialize;

use super::{Session, WebResult};
use crate::page::PageRequest;
use crate::service::{Actor, connect, workspaces};
use crate::texts::{say, say_html};
use crate::ui::brand::lockup;
use crate::ui::empty_state;
use crate::ui::layout::{Document, document};
use crate::ui::shell::{csrf_field, language_switch};
use crate::{App, Error, Language};

/// Straight into the only workspace, or to the picker.
pub async fn home(State(app): State<App>, session: Session) -> WebResult<Redirect> {
    let list = app
        .call(move |app| workspaces::list(app, &session.actor, &PageRequest::default()))
        .await?;
    Ok(match list.items.as_slice() {
        [only] => Redirect::to(&format!("/w/{}/board", only.slug)),
        _ => Redirect::to("/workspaces"),
    })
}

/// Where to go from the login. Whoever was on the way to a workspace's front page and has no agent
/// connected there gets to connect one instead, this once. A link to anything else is followed.
pub fn after_login(app: &App, actor: &Actor, next: &str) -> Result<String, Error> {
    let list = workspaces::list(app, actor, &all())?.items;
    let wanted = next
        .strip_prefix("/w/")
        .map(|rest| rest.strip_suffix("/board").unwrap_or(rest));
    let front = match (next, wanted, list.as_slice()) {
        ("/", _, [only]) => only,
        ("/", _, [_, _, ..]) => return Ok("/workspaces?new=true".into()),
        (_, Some(slug), list) => match list.iter().find(|workspace| workspace.slug == slug) {
            Some(workspace) => workspace,
            None => return Ok(next.into()),
        },
        _ => return Ok(next.into()),
    };
    let offers = connect::to_offer(app, actor, std::slice::from_ref(front))?;
    Ok(match offers.as_slice() {
        [] => next.into(),
        [slug, ..] => format!("/w/{slug}/connect"),
    })
}

fn all() -> PageRequest {
    PageRequest {
        limit: Some(100),
        cursor: None,
    }
}

#[derive(Deserialize)]
pub struct Arriving {
    /// Straight from the login.
    #[serde(default)]
    new: bool,
}

pub async fn open(Path(ws): Path<String>, _: super::Cx) -> Redirect {
    Redirect::to(&format!("/w/{ws}/board"))
}

pub async fn picker(
    lang: Language,
    State(app): State<App>,
    session: Session,
    Query(arriving): Query<Arriving>,
) -> WebResult<Html> {
    let actor = session.actor.clone();
    let (list, offers) = app
        .call(move |app| {
            let list = workspaces::list(app, &actor, &all())?;
            let offers = match arriving.new {
                true => connect::to_offer(app, &actor, &list.items)?,
                false => Vec::new(),
            };
            Ok((list, offers))
        })
        .await?;
    let front = |slug: &String| match offers.contains(slug) {
        true => format!("/w/{slug}/connect"),
        false => format!("/w/{slug}/board"),
    };
    Ok(document(
        Document::new(lang, say!(lang, workspaces::title)),
        html! {
            main.single {
                div.sheet.alone.picker {
                    (lockup())
                    h1 { (say!(lang, workspaces::title)) }
                    @if list.items.is_empty() {
                        (empty_state(
                            say!(lang, workspaces::you_not_in_any_workspace),
                            say_html!(lang, workspaces::ask_whoever_administers_to_add),
                        ))
                    } @else {
                        ul {
                            @for workspace in &list.items {
                                li {
                                    a href=(front(&workspace.slug)) {
                                        strong { (workspace.name) }
                                        @if workspace.slug != workspace.name { span.muted { (workspace.slug) } }
                                        span.chevron aria-hidden="true" {}
                                    }
                                }
                            }
                        }
                    }
                    form.row method="post" action="/logout" {
                        (csrf_field(&session.csrf))
                        span.muted { (session.user.display_name) }
                        @if session.user.is_admin { a href="/admin" { (say!(lang, workspaces::administration)) } }
                        button.quiet { (say!(lang, workspaces::log_out)) }
                    }
                }
                (language_switch(lang, &session.csrf, "/workspaces"))
            }
        },
    ))
}
