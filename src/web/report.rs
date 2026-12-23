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
use crate::ui::form::{Form, field, form, panel, select, submit, text_input};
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
    let message = match &error {
        Error::Invalid {
            field: "reason", ..
        } => lang.pick(
            format!("Say what is wrong in one line of up to {REASON_MAX} characters."),
            format!("Diga o que há de errado em uma linha de até {REASON_MAX} caracteres."),
        ),
        Error::RateLimited { .. } => lang
            .pick(
                "There were many reports today, and they were received. Try again tomorrow.",
                "Já houve muitas denúncias hoje, e elas foram recebidas. Tente de novo amanhã.",
            )
            .to_owned(),
        _ => return Err(error.into()),
    };
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::CONFLICT);
    let page = form_page(&app, &cx, from, Some((&sent, &message))).await?;
    Ok((status, page).into_response())
}

fn title(lang: Language) -> &'static str {
    lang.pick("Report abuse", "Denunciar abuso")
}

async fn form_page(
    app: &App,
    cx: &Cx,
    from: From,
    refused: Option<(&Sent, &str)>,
) -> WebResult<Html> {
    let lang = cx.lang;
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let asked = from.clone();
    let mut options = app
        .call(move |app| {
            let mut options = Vec::new();
            if let Some(card) = asked.card {
                let card = cards::get(app, &actor, &slug, &card)?;
                let words = format!("{}: {} {}", lang.pick("Card", "Card"), card.key, card.title);
                options.push((format!("card:{}", card.key), words));
                options.extend(card.attachments.iter().map(|file| of_file(lang, file)));
                let page = PageRequest {
                    limit: Some(50),
                    cursor: None,
                };
                for comment in comments::list(app, &actor, &slug, &card.key, &page)?.items {
                    let name = &comment.author.name;
                    let start: String = comment.body.chars().take(60).collect();
                    let words = lang.pick(
                        format!("Comment of {name}: {start}"),
                        format!("Comentário de {name}: {start}"),
                    );
                    options.push((format!("comment:{}", comment.id), words));
                }
            }
            if let Some(page) = asked.page {
                let view = wiki::get(app, &actor, &slug, &page, wiki::View::default())?;
                let words = format!("{}: {}", lang.pick("Page", "Página"), view.info.title);
                options.push((format!("page:{}", view.info.slug), words));
                options.extend(view.attachments.iter().map(|file| of_file(lang, file)));
            }
            Ok(options)
        })
        .await?;
    options.push((
        "workspace:".into(),
        lang.pick("The whole workspace", "O workspace inteiro")
            .into(),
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
        error: refused.map(|(_, message)| message),
    };
    let chosen = refused.map_or("", |(sent, _)| sent.what.as_str());
    let typed = refused.map_or("", |(sent, _)| sent.reason.as_str());
    let hint = lang.pick(
        "It goes to whoever runs this server, with a copy of what you report and your name. Of a file, only its name, type, size and SHA-256 go. Nobody in the workspace is told, its admins included.",
        "Vai para quem administra este servidor, com uma cópia do que você denuncia e o seu nome. De um arquivo, vão só o nome, o tipo, o tamanho e o SHA-256. Ninguém do workspace fica sabendo, nem os admins dele.",
    );
    let content = html! {
        (page_header(lang, title(lang), false))
        (panel(lang.pick("What is wrong", "O que há de errado"), Some(hint), form(&to, html! {
            (field(lang.pick("What you report", "O que você denuncia"), None, select("what", chosen, &options)))
            (field(
                lang.pick("Reason", "Motivo"),
                Some(lang.pick("Spam, threats, somebody's private data…", "Spam, ameaças, dados pessoais de alguém…")),
                text_input("reason", typed, REASON_MAX, true),
            ))
            (submit("report", lang.pick("Send report", "Enviar denúncia"), true))
        })))
    };
    Ok(cx.page(title(lang), nav(&from), content))
}

fn of_file(lang: Language, file: &FileRef) -> (String, String) {
    let words = format!("{}: {}", lang.pick("File", "Arquivo"), file.name);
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
        (panel(lang.pick("Report sent", "Denúncia enviada"), None, html! {
            p { (lang.pick(
                "Whoever runs this server will look at it. You will not get an answer here.",
                "Quem administra este servidor vai analisar. Você não vai receber uma resposta aqui.",
            )) }
            p { (lang.pick("Reference: ", "Referência: ")) code { (receipt.reference) } }
            p { a href=(cx.path("board")) { (lang.pick("Back to the board", "Voltar ao board")) } }
        }))
    };
    cx.page(title(lang), Nav::Board, content)
}
