//! /admin/overview: how agents use the instance, for its admins. Names and counts, and no content. There is
//! no API or MCP of it.

use axum::extract::{Query, State};
use maud::{Html, html};
use serde::Deserialize;

use super::WebResult;
use super::admin::{Superadmin, Tab};
use crate::operation::Surface;
use crate::service::overview::{self, Attention, DAYS, Number, OperationRow, Report};
use crate::service::usage;
use crate::texts::{say, say_html};
use crate::time::Timestamp;
use crate::ui::brand::{State as Mood, symbol};
use crate::ui::form::panel;
use crate::ui::overview::{About, Cell, Change, Figure, figure, numbers_table, operation_name};
use crate::ui::usage::size;
use crate::ui::{empty_state, tag};
use crate::{App, Language};

#[derive(Deserialize)]
pub(super) struct Period {
    #[serde(default = "a_week")]
    days: i64,
}

fn a_week() -> i64 {
    7
}

pub(super) async fn show(
    State(app): State<App>,
    admin: Superadmin,
    Query(Period { days }): Query<Period>,
) -> WebResult<Html> {
    let lang = admin.lang;
    let actor = admin.session.actor.clone();
    let report = app
        .call(move |app| {
            // The last minute too, which is still in memory.
            overview::flush(app)?;
            usage::flush(app)?;
            overview::today(app)?;
            let room = app.config().max_files_total;
            overview::report(app, &actor, days, room)
        })
        .await?;
    let title = say!(lang, overview::overview);
    Ok(admin.page(title, Some(Tab::Overview), content(lang, &report)))
}

fn content(lang: Language, report: &Report) -> Html {
    let period = |days: i64| match days {
        1 => say!(lang, admin::last_day).to_owned(),
        _ => say!(lang, overview::days, count = days),
    };
    html! {
        div.overview {
            p.hint { (say!(lang, overview::counts_only)) }
            nav.period aria-label=(say!(lang, admin::period)) {
                @for days in DAYS {
                    a href={ "/admin/overview?days=" (days) } aria-current=[(days == report.days).then_some("true")] {
                        (period(days))
                    }
                }
            }
            p.hint { (say!(lang, overview::how_to_read)) " " (since(lang, report)) }
            @if !report.counting {
                p.notice { (say_html!(lang, overview::counting_is_off)) }
            }
            @if report.to_count > 0 {
                p.notice { (say!(lang, overview::past_still_counted, count = report.to_count)) }
            }
            (attention(lang, report))
            (who(lang, report))
            (tools(lang, report))
            (work(lang, report))
        }
    }
}

/// From when each kind of number is.
fn since(lang: Language, report: &Report) -> Html {
    let day = |since: Option<Timestamp>| since.map(|since| since.date(lang));
    html! {
        @if let Some(date) = day(report.calls_since) { (say!(lang, overview::calls_since, date = date)) " " }
        @if let Some(date) = day(report.active_since) { (say!(lang, overview::active_since, date = date)) " " }
        @if let Some(date) = day(report.work_since) { (say!(lang, overview::cards_since, date = date)) }
    }
}

fn change(number: Number) -> Change {
    match (number.percent(), number.before) {
        (Some(percent), _) => Change::Percent(percent),
        (None, Some(before)) => Change::Before(before),
        (None, None) => Change::Unknown,
    }
}

fn count(lang: Language, number: Number) -> Cell {
    match number {
        // None now and none then: a zero says it all.
        Number {
            now: 0,
            before: Some(0),
        } => Cell::words("0"),
        _ => Cell::count(lang, number.now, change(number)),
    }
}

fn agents(lang: Language, known: Option<i64>) -> Cell {
    Cell::words(known.map_or("—".into(), |agents| lang.number(agents)))
}

fn surface(name: &str) -> &'static str {
    match name {
        "mcp" => "MCP",
        "cli" => "CLI",
        _ => "API",
    }
}

fn about(name: Html) -> About {
    About { tag: None, name }
}

fn operation(on: &str, name: &str) -> About {
    About {
        tag: Some(surface(on)),
        name: operation_name(name),
    }
}

fn workspace(slug: &str) -> Html {
    html! { a href={ "/admin/workspaces/" (slug) } { (slug) } }
}

/// `workspace/agent`, or the id of one that is gone.
fn agent(name: &str) -> Html {
    html! {
        @if name.contains('/') { a href={ "/admin/agents/" (name) } { (name) } } @else { (name) }
    }
}

// ---- What needs attention ----

fn attention(lang: Language, report: &Report) -> Html {
    let title = say!(lang, overview::needs_attention);
    panel(
        title,
        None,
        html! {
            @if report.attention.is_empty() {
                (symbol(Mood::Satisfied))
                (empty_state(say!(lang, overview::all_is_well), html! { (say!(lang, overview::nothing_needs_attention)) }))
            } @else {
                ul.warnings { @for found in &report.attention { li { (one(lang, found)) } } }
            }
        },
    )
}

fn one(lang: Language, found: &Attention) -> Html {
    let before = |number: &Number| {
        let before = number
            .before
            .map(|before| say!(lang, overview::times_before, count = before));
        html! { @if let Some(before) = before { (before) " " } }
    };
    match found {
        Attention::Closed { workspace: slug } => {
            html! {
                p { (say_html!(lang, database::workspace_does_not_open, workspace = workspace(slug))) }
                p.hint { (say!(lang, database::put_its_file_back)) }
            }
        }
        Attention::Failing {
            surface: on,
            operation,
            reason,
            calls,
        } => {
            html! {
                p { (tag(surface(on))) " " (say_html!(
                    lang, overview::failed_times, operation = operation, count = calls.now
                )) }
                p.hint { (before(calls)) (say_html!(lang, overview::error_is_ours, reason = reason)) }
            }
        }
        Attention::Refusing {
            surface: on,
            operation,
            reason,
            calls,
        } => {
            html! {
                p { (tag(surface(on))) " " (say_html!(
                    lang, overview::refused_times, operation = operation, reason = reason, count = calls.now
                )) }
                p.hint { (before(calls)) (say!(lang, overview::refusals_may_not_help)) }
            }
        }
        Attention::Looping {
            agent: name,
            surface: on,
            operation,
            reason,
            calls,
            at,
        } => {
            html! {
                p { (tag(surface(on))) " " (say_html!(
                    lang, overview::agent_repeats,
                    agent = agent(name), operation = operation, reason = reason, count = *calls
                )) }
                p.hint { (say!(lang, overview::it_repeats_what_fails, time = at.absolute(lang))) }
            }
        }
        Attention::NearlyFull {
            workspace: slug,
            percent,
            bytes,
            limit,
        } => {
            let (size, limit) = (size(lang, *bytes), size(lang, *limit));
            html! {
                p { (say_html!(lang, overview::nearly_full, workspace = workspace(slug), percent = percent)) }
                p.hint { (say!(lang, overview::size_of_limit, size = size, limit = limit)) }
            }
        }
        Attention::Limited {
            workspace: slug,
            times,
        } => {
            html! {
                p { (say_html!(lang, overview::told_to_wait, workspace = workspace(slug), count = *times)) }
                p.hint { a href="/admin/usage?window=week" { (say!(lang, overview::see_who_asks)) } }
            }
        }
    }
}

// ---- Who uses it ----

fn who(lang: Language, report: &Report) -> Html {
    let title = say!(lang, overview::who_uses_it);

    let of = |value: fn(&overview::Day) -> i64| -> Vec<_> {
        let days = report.by_day.iter();
        days.filter_map(|day| Some((day.date?.into(), value(day))))
            .collect()
    };
    let charts = [
        (
            say!(lang, overview::active_workspaces),
            of(|day| day.workspaces),
        ),
        (say!(lang, overview::active_people), of(|day| day.users)),
        (say!(lang, overview::active_agents), of(|day| day.agents)),
        (say!(lang, overview::calls_of_agents), of(|day| day.calls)),
    ];
    let mut by_day_heads = vec![say!(lang, overview::day)];
    by_day_heads.extend(charts.iter().map(|(title, _)| *title));
    let by_day: Vec<_> = report
        .by_day
        .iter()
        .rev()
        .map(|day| {
            let date = day.date.map(|date| date.date(lang)).unwrap_or_default();
            let counts = [day.workspaces, day.users, day.agents, day.calls];
            let cells = counts.map(|count| Cell::words(lang.number(count)));
            (about(html! { (date) }), cells.into())
        })
        .collect();

    // Of who was active, more is known than of each day.
    let active = |kind: &str| report.active.iter().find(|row| row.kind == kind);
    let last_week = |value: fn(&overview::Day) -> i64| -> i64 {
        report.by_day.iter().rev().take(7).map(value).sum()
    };
    let figures = charts
        .iter()
        .zip(["workspaces", "users", "agents", "calls"]);
    let figures = figures.map(|((title, days), kind)| {
        let (now, more) = match active(kind) {
            Some(row) => (
                count(lang, row.week),
                vec![
                    (
                        say!(lang, overview::today),
                        Cell::words(lang.number(row.today)),
                    ),
                    (say!(lang, overview::new_in_period), count(lang, row.new)),
                ],
            ),
            None => {
                let words = |number| Cell::words(lang.number(number));
                (
                    words(last_week(|day| day.calls)),
                    vec![
                        (
                            say!(lang, overview::refused),
                            words(last_week(|day| day.refused)),
                        ),
                        (
                            say!(lang, overview::failed),
                            words(last_week(|day| day.failed)),
                        ),
                    ],
                )
            }
        };
        let of = say!(lang, overview::in_seven_days);
        figure(
            lang,
            &Figure {
                title,
                now,
                of,
                days,
                more,
            },
        )
    });

    let growth: Vec<_> = [
        (say!(lang, overview::texts_with_history), report.texts),
        (say!(lang, overview::files), report.files),
    ]
    .into_iter()
    .map(|(name, bytes)| {
        let before = match bytes.before {
            Some(before) => size(lang, bytes.now - before),
            None => "—".into(),
        };
        let cells = vec![Cell::words(size(lang, bytes.now)), Cell::words(before)];
        (about(html! { (name) }), cells)
    })
    .collect();
    let growth_title = say!(lang, overview::data);
    let growth_heads = [
        growth_title,
        say!(lang, overview::now),
        say!(lang, overview::grew_in_period),
    ];
    panel(
        title,
        None,
        html! {
            div.charts { @for figure in figures { (figure) } }
            details {
                summary { (say!(lang, overview::day_by_day)) }
                (numbers_table(lang, say!(lang, overview::day_by_day), &by_day_heads, &by_day))
            }
            (steps(lang, report))
            h3 { (growth_title) }
            (numbers_table(lang, growth_title, &growth_heads, &growth))
        },
    )
}

fn steps(lang: Language, report: &Report) -> Html {
    let steps = &report.steps;
    let created = steps.created.now;
    let rows: Vec<_> = [
        (say!(lang, overview::created), steps.created),
        (say!(lang, overview::connected), steps.connected),
        (say!(lang, overview::claimed_a_card), steps.claimed),
        (say!(lang, overview::completed_a_card), steps.completed),
    ]
    .into_iter()
    .map(|(name, number)| {
        let part = match number.now {
            _ if created == 0 => "—".into(),
            now => say!(lang, overview::part_of, part = now, all = created),
        };
        (
            about(html! { (name) }),
            vec![count(lang, number), Cell::words(part)],
        )
    })
    .collect();
    let title = say!(lang, overview::steps);
    let heads = [
        say!(lang, overview::step),
        say!(lang, overview::agents),
        say!(lang, overview::of_those_created),
    ];
    html! {
        h3 { (title) }
        p.hint { (say!(lang, overview::steps_are_of)) }
        (numbers_table(lang, title, &heads, &rows))
    }
}

// ---- Tools and commands ----

fn milliseconds(lang: Language, under: Option<u64>) -> Cell {
    Cell::words(match under {
        Some(under) if under < 1000 => say!(lang, overview::under_milliseconds, number = under),
        Some(under) => say!(lang, overview::under_seconds, number = under / 1000),
        None => say!(lang, overview::over_five_seconds).into(),
    })
}

fn tools(lang: Language, report: &Report) -> Html {
    let title = say!(lang, overview::mcp_and_cli);
    let row = |row: &OperationRow| {
        let cells = vec![
            count(lang, row.calls),
            count(lang, row.refused),
            count(lang, row.failed),
            milliseconds(lang, row.half_under),
            milliseconds(lang, row.most_under),
            Cell::words(row.answer.map_or("—".into(), |bytes| size(lang, bytes))),
        ];
        (operation(&row.surface, &row.operation), cells)
    };
    let rows: Vec<_> = report.operations.iter().map(row).collect();
    let heads = [
        say!(lang, overview::what),
        say!(lang, overview::calls),
        say!(lang, overview::refused),
        say!(lang, overview::failed),
        say!(lang, overview::half_took),
        say!(lang, overview::most_took),
        say!(lang, overview::answer_on_average),
    ];
    let (first, rest) = rows.split_at(rows.len().min(12));
    let table = |rows| numbers_table(lang, title, &heads, rows);
    panel(
        title,
        None,
        html! {
            @if rows.is_empty() {
                (empty_state(say!(lang, overview::no_calls), html! {
                    (say!(lang, admin::counts_appear_here_within_minute))
                }))
            } @else {
                (table(first))
                @if !rest.is_empty() {
                    details {
                        summary { (say!(lang, overview::more, count = rest.len())) }
                        (table(rest))
                    }
                }
                (slowest(lang, report))
                (refusals(lang, report))
                (clients(lang, report))
                (unused(lang, report))
            }
        },
    )
}

fn slowest(lang: Language, report: &Report) -> Html {
    let title = say!(lang, overview::slowest);
    let heads = [
        say!(lang, overview::what),
        say!(lang, overview::most_took),
        say!(lang, overview::half_took),
        say!(lang, overview::calls),
    ];
    let rows: Vec<_> = report
        .slowest()
        .into_iter()
        .map(|row| {
            let cells = vec![
                milliseconds(lang, row.most_under),
                milliseconds(lang, row.half_under),
                Cell::words(lang.number(row.calls.now)),
            ];
            (operation(&row.surface, &row.operation), cells)
        })
        .collect();
    html! {
        h3 { (title) }
        p.hint { (say!(lang, overview::slowest_hint)) }
        (numbers_table(lang, title, &heads, &rows))
    }
}

fn refusals(lang: Language, report: &Report) -> Html {
    let title = say!(lang, overview::refusals_met_most);
    let heads = [
        say!(lang, overview::what),
        say!(lang, overview::reason),
        say!(lang, overview::times),
        say!(lang, overview::agents),
    ];
    let rows: Vec<_> = report
        .refusals
        .iter()
        .take(15)
        .map(|row| {
            let cells = vec![
                Cell::words(row.reason.as_str()),
                count(lang, row.calls),
                agents(lang, row.agents),
            ];
            (operation(&row.surface, &row.operation), cells)
        })
        .collect();
    html! {
        @if !rows.is_empty() {
            h3 { (title) }
            p.hint { (say!(lang, overview::refusals_are_texts)) }
            (numbers_table(lang, title, &heads, &rows))
        }
    }
}

fn clients(lang: Language, report: &Report) -> Html {
    let title = say!(lang, overview::clients);
    let heads = [
        title,
        say!(lang, overview::calls),
        say!(lang, overview::agents),
    ];
    let rows: Vec<_> = report
        .clients
        .iter()
        .map(|row| {
            let name = match row.client.as_str() {
                "" => html! { (say!(lang, overview::client_does_not_say)) },
                "other" => html! { (say!(lang, overview::other_clients)) },
                name => html! { (name) " " (row.version) },
            };
            let about = About {
                tag: Some(surface(&row.surface)),
                name,
            };
            let calls = Cell::words(lang.number(row.calls));
            (about, vec![calls, agents(lang, row.agents)])
        })
        .collect();
    let version = report.server_version;
    html! {
        h3 { (title) }
        p.hint { (say!(lang, overview::clients_name_themselves)) }
        (numbers_table(lang, title, &heads, &rows))
        @if !report.old_command_lines.is_empty() {
            h3 { (say!(lang, overview::older_command_lines)) }
            p.hint { (say!(lang, overview::older_than_server, version = version)) }
            ul.items { @for old in &report.old_command_lines {
                li { div.row { (agent(&old.agent)) (tag(&old.version)) } }
            } }
        }
    }
}

fn unused(lang: Language, report: &Report) -> Html {
    let count = report.unused.len();
    html! {
        @if count > 0 {
            details {
                summary { (say!(lang, overview::nobody_used, count = count)) }
                @for on in [Surface::Mcp, Surface::Cli] {
                    p.names {
                        (tag(surface(overview::surface_name(on))))
                        @for row in report.unused.iter().filter(|row| row.surface == on) { code { (row.operation) } }
                    }
                }
            }
        }
    }
}

// ---- Work ----

fn work(lang: Language, report: &Report) -> Html {
    let title = say!(lang, overview::work);
    let took = |under: Option<i64>| match under {
        Some(minutes) if minutes < 60 => say!(lang, overview::under_minutes, number = minutes),
        Some(minutes) if minutes < 1440 => say!(lang, overview::under_hours, number = minutes / 60),
        Some(minutes) => say!(lang, overview::under_days, count = minutes / 1440),
        None => say!(lang, overview::over_seven_days).into(),
    };
    let rows: Vec<_> = report
        .work
        .iter()
        .map(|row| {
            let took = match row.done_from_a_claim {
                0 => "—".into(),
                _ => took(row.half_done_under),
            };
            let cells = vec![
                count(lang, row.created),
                count(lang, row.claimed),
                count(lang, row.completed),
                count(lang, row.expired),
                Cell::words(took),
            ];
            (about(workspace(&row.workspace)), cells)
        })
        .collect();
    let heads = [
        say!(lang, overview::workspace),
        say!(lang, overview::cards_created),
        say!(lang, overview::claimed),
        say!(lang, overview::completed),
        say!(lang, overview::claims_expired),
        say!(lang, overview::half_done_in),
    ];
    let hint = say!(lang, overview::work_hint);
    panel(
        title,
        Some(hint),
        html! {
            @if rows.is_empty() {
                (empty_state(say!(lang, overview::no_work), html! {
                    (say!(lang, overview::no_work_hint))
                }))
            } @else {
                (numbers_table(lang, title, &heads, &rows))
            }
        },
    )
}
