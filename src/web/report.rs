//! /w/{ws}/report: telling the instance's admins about something in the workspace. Everybody in it can,
//! viewers included, and nobody else in it hears of it.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::{CsrfForm, Cx, WebResult};
use crate::page::PageRequest;
use crate::service::attachments::FileRef;
use crate::service::board::{cards, comments};
use crate::service::reports::{self, NewReport, REASON_MAX, Receipt, What};
use crate::service::wiki;
use crate::texts::{say, say_html};
use crate::ui::form::{Form, Refused, checked, field, form, panel, select, submit, text_input};
use crate::ui::shell::{Nav, page_header};
use crate::{App, Error, Language};

pub fn router() -> Router<App> {
    Router::new().route("/w/{ws}/report", get(show).post(send))
}

/// The page that the person came from. Neither is there for the workspace alone.
#[derive(Clone, Default, Deserialize)]
struct From {
    card: Option<String>,
    page: Option<String>,
}

#[derive(Deserialize)]
struct Sent {
    /// `card:FM-1`, `comment:<id>`, `page:slug`, `file:<id>` or `workspace:`.
    what: String,
    reason: String,
}

async fn show(State(app): State<App>, cx: Cx, Query(from): Query<From>) -> WebResult<Html> {
    form_page(&app, &cx, from, None).await
}

async fn send(
    State(app): State<App>,
    cx: Cx,
    Path(_): Path<String>,
    Query(from): Query<From>,
    CsrfForm(sent): CsrfForm<Sent>,
) -> WebResult<Response> {
    let (what, id) = sent.what.split_once(':').unwrap_or((&sent.what, ""));
    let what = match what {
        "card" => What::Card,
        "comment" => What::Comment,
        "page" => What::Page,
        "file" => What::File,
        "workspace" => What::Workspace,
        _ => return Err(Error::BadRequest("unknown subject".into()).into()),
    };
    let new = NewReport {
        what,
        id: Some(id.to_owned()).filter(|id| !id.is_empty()),
        reason: sent.reason.clone(),
    };
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let done = app
        .call(move |app| reports::create(app, &actor, &slug, new))
        .await;
    let lang = cx.lang;
    let error = match done {
        Ok(receipt) => return Ok(thanks(&cx, &receipt).into_response()),
        Err(error) => error,
    };
    let (message, field) = match &error {
        Error::Invalid {
            field: "reason", ..
        } => (
            say!(lang, report::say_what_wrong_in_one, reason_max = REASON_MAX),
            Some("reason"),
        ),
        Error::RateLimited { .. } => (
            say!(lang, report::there_were_many_reports_today).to_owned(),
            None,
        ),
        _ => return Err(error.into()),
    };
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::CONFLICT);
    let refusal = Refused {
        message: &message,
        field,
    };
    let page = form_page(&app, &cx, from, Some((&sent, refusal))).await?;
    Ok((status, page).into_response())
}

fn title(lang: Language) -> &'static str {
    say!(lang, report::report_abuse)
}

async fn form_page(
    app: &App,
    cx: &Cx,
    from: From,
    refused: Option<(&Sent, Refused<'_>)>,
) -> WebResult<Html> {
    let lang = cx.lang;
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let asked = from.clone();
    let mut options = app
        .call(move |app| {
            let mut options = Vec::new();
            if let Some(card) = asked.card {
                let card = cards::get(app, &actor, &slug, &card)?;
                let words = format!("{}: {} {}", say!(lang, report::card), card.key, card.title);
                options.push((format!("card:{}", card.key), words));
                options.extend(card.attachments.iter().map(|file| of_file(lang, file)));
                let page = PageRequest {
                    limit: Some(50),
                    cursor: None,
                };
                for comment in comments::list(app, &actor, &slug, &card.key, &page)?.items {
                    let name = &comment.author.name;
                    let start: String = comment.body.chars().take(60).collect();
                    let words = say!(lang, report::comment, name = name, start = start);
                    options.push((format!("comment:{}", comment.id), words));
                }
            }
            if let Some(page) = asked.page {
                let view = wiki::get(app, &actor, &slug, &page, wiki::View::default())?;
                let words = format!("{}: {}", say!(lang, report::page), view.info.title);
                options.push((format!("page:{}", view.info.slug), words));
                options.extend(view.attachments.iter().map(|file| of_file(lang, file)));
            }
            Ok(options)
        })
        .await?;
    options.push((
        "workspace:".into(),
        say!(lang, report::whole_workspace).into(),
    ));
    let options: Vec<(&str, &str)> = options
        .iter()
        .map(|(value, words)| (value.as_str(), words.as_str()))
        .collect();
    let query = [("card", &from.card), ("page", &from.page)];
    let query: Vec<_> = query
        .into_iter()
        .filter_map(|(name, value)| value.as_ref().map(|value| (name, value)))
        .collect();
    let query = serde_urlencoded::to_string(query).unwrap_or_default();
    let to = Form {
        to: &format!("{}?{query}", cx.path("report")),
        csrf: &cx.session.csrf,
        error: refused.map(|(_, refused)| refused),
    };
    let chosen = refused.map_or("", |(sent, _)| sent.what.as_str());
    let typed = refused.map_or("", |(sent, _)| sent.reason.as_str());
    let hint = say!(lang, report::goes_to_whoever_runs_this);
    let content = html! {
        (page_header(lang, title(lang), false))
        (panel(say!(lang, report::what_wrong), Some(hint), form(&to, html! {
            (field(say!(lang, report::what_you_report), None, select("what", chosen, &options)))
            (checked(to.error, "reason", field(
                say!(lang, report::reason),
                Some(say!(lang, report::spam_threats_somebodys_private_data)),
                text_input("reason", typed, REASON_MAX, true, to.error),
            )))
            (submit("report", say!(lang, report::send_report), true))
        })))
    };
    Ok(cx.page(title(lang), nav(&from), content))
}

fn of_file(lang: Language, file: &FileRef) -> (String, String) {
    let words = format!("{}: {}", say!(lang, report::file), file.name);
    (format!("file:{}", file.id), words)
}

fn nav(from: &From) -> Nav {
    if from.page.is_some() {
        Nav::Wiki
    } else {
        Nav::Board
    }
}

fn thanks(cx: &Cx, receipt: &Receipt) -> Html {
    let lang = cx.lang;
    let content = html! {
        (page_header(lang, title(lang), false))
        (panel(say!(lang, report::report_sent), None, html! {
            p { (say!(lang, report::whoever_runs_this_server_will)) }
            p { (say_html!(lang, report::reference, reference = receipt.reference)) }
            p { a href=(cx.path("board")) { (say!(lang, report::back_to_board)) } }
        }))
    };
    cx.page(title(lang), Nav::Board, content)
}
