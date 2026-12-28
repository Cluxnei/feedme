//! Who did what in a workspace, people and agents alike. It only reads, and only here: there is no API, command or
//! tool of it.

use axum::extract::{Query, State};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::activity::author;
use super::{Cx, WebResult};
use crate::service::analytics::{self, Grouping, Measure, Period, Report, Span};
use crate::texts::say;
use crate::ui::empty_state;
use crate::ui::form::panel;
use crate::ui::overview::{About, Cell, Days, Head, days_chart, numbers_table};
use crate::ui::shell::{Nav, page_header};
use crate::{App, Language};

pub fn router() -> Router<App> {
    Router::new().route("/w/{ws}/analytics", get(show))
}

#[derive(Clone, Copy, Deserialize)]
struct Asked {
    #[serde(default)]
    days: Period,
    #[serde(default)]
    sort: Measure,
    /// A heading of the ranking was followed: it takes the focus again, which brings it in sight. It stays in the
    /// address, so loading that again does the same.
    #[serde(default)]
    focus: bool,
}

async fn show(State(app): State<App>, cx: Cx, Query(asked): Query<Asked>) -> WebResult<Html> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let report = app
        .call(move |app| analytics::report(app, &actor, &slug, asked.days, asked.sort))
        .await?;
    let title = say!(cx.lang, analytics::title);
    let content = html! {
        (page_header(cx.lang, title, false))
        div.overview.wide.analytics { (content(&cx, asked, &report)) }
    };
    Ok(cx.page(title, Nav::Analytics, content))
}

fn address(cx: &Cx, days: Period, sort: Measure) -> String {
    let (days, sort) = (days.name(), sort.name());
    cx.path(&format!("analytics?days={days}&sort={sort}"))
}

fn label(lang: Language, measure: Measure) -> &'static str {
    match measure {
        Measure::CardsCreated => say!(lang, analytics::cards_created),
        Measure::CardsFinished => say!(lang, analytics::cards_finished),
        Measure::PagesCreated => say!(lang, analytics::pages_created),
        Measure::PageEdits => say!(lang, analytics::page_edits),
        Measure::Comments => say!(lang, analytics::comments),
    }
}

fn content(cx: &Cx, asked: Asked, report: &Report) -> Html {
    let lang = cx.lang;
    let period = |period: Period| match period.days() {
        Some(days) => say!(lang, overview::days, count = days),
        None => say!(lang, analytics::all_time).to_owned(),
    };
    html! {
        nav.period aria-label=(say!(lang, admin::period)) {
            @for days in Period::EVERY {
                a href=(address(cx, days, asked.sort)) aria-current=[(days == asked.days).then_some("true")] {
                    (period(days))
                }
            }
        }
        @if report.authors.is_empty() {
            (empty_state(say!(lang, admin::nothing_in_this_period), html! { (say!(lang, analytics::empty_hint)) }))
        } @else {
            div.sheet {
                dl.totals {
                    @for measure in Measure::EVERY {
                        div { dt { (label(lang, measure)) } dd { (lang.number(report.totals.of(measure))) } }
                    }
                }
            }
            (charts(lang, report))
            (ranking(cx, asked, report))
        }
    }
}

fn charts(lang: Language, report: &Report) -> Html {
    let title = match report.grouping {
        Grouping::Day => say!(lang, analytics::by_day),
        Grouping::Week => say!(lang, analytics::by_week),
        Grouping::Month => say!(lang, analytics::by_month),
    };
    let days = |span: &Span| Days {
        first: span.first,
        last: span.last,
    };
    let of = |value: fn(&Span) -> i64| -> Vec<_> {
        let spans = report.spans.iter();
        spans.map(|span| (days(span), value(span))).collect()
    };
    let charts = [
        (Measure::CardsCreated, of(|span| span.cards)),
        (Measure::PagesCreated, of(|span| span.pages)),
    ]
    .map(|(measure, bars)| (label(lang, measure), bars));
    let heads = [say!(lang, analytics::when), charts[0].0, charts[1].0];
    let rows: Vec<_> = report
        .spans
        .iter()
        .rev()
        .map(|span| {
            let about = About {
                tag: None,
                name: html! { (days(span).words(lang)) },
            };
            let counts = [span.cards, span.pages];
            (
                about,
                counts.map(|count| Cell::words(lang.number(count))).into(),
            )
        })
        .collect();
    let in_a_table = say!(lang, analytics::in_a_table);
    panel(
        title,
        None,
        html! {
            div.charts { @for (title, bars) in &charts { (days_chart(lang, title, bars)) } }
            details {
                summary { (in_a_table) }
                (numbers_table(lang, in_a_table, &heads, &rows))
            }
        },
    )
}

fn ranking(cx: &Cx, asked: Asked, report: &Report) -> Html {
    let lang = cx.lang;
    let mut heads = vec![Head::from(say!(lang, analytics::who))];
    heads.extend(Measure::EVERY.map(|measure| Head {
        words: label(lang, measure),
        sort: Some((
            format!("{}&focus=true", address(cx, asked.days, measure)),
            measure == asked.sort,
        )),
        focus: asked.focus && measure == asked.sort,
    }));
    let rows: Vec<_> = report
        .authors
        .iter()
        .map(|row| {
            let by = author(cx.slug(), &row.author);
            let about = About {
                tag: None,
                name: html! { (by.avatar(lang)) (by.name()) },
            };
            let counts = Measure::EVERY.map(|measure| row.counts.of(measure));
            (
                about,
                counts.map(|count| Cell::words(lang.number(count))).into(),
            )
        })
        .collect();
    let title = say!(lang, analytics::by_author);
    let shown = report.authors.len();
    panel(
        title,
        Some(say!(lang, analytics::what_counts)),
        html! {
            (numbers_table(lang, title, &heads, &rows))
            @if shown < report.all_authors {
                p.hint {
                    (say!(lang, analytics::only_the_first, shown = lang.number(shown as i64),
                          total = lang.number(report.all_authors as i64)))
                }
            }
        },
    )
}
