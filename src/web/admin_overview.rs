//! /admin/overview: how agents use the instance, for its admins. Names and counts, and no content. There is
//! no API or MCP of it.

use axum::extract::{Query, State};
use maud::{Html, html};
use serde::Deserialize;

use super::WebResult;
use super::admin::{Superadmin, Tab};
use crate::operation::Surface;
use crate::service::overview::{self, Active, Attention, DAYS, Number, OperationRow, Report};
use crate::ui::form::panel;
use crate::ui::overview::{About, Cell, Change, days_chart, numbers_table, operation_name};
use crate::ui::usage::{grouped, size};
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
            let room = app.config().max_files_total;
            overview::report(app, &actor, days, room)
        })
        .await?;
    let title = lang.pick("Overview", "Visão geral");
    Ok(admin.page(title, Some(Tab::Overview), content(lang, &report)))
}

fn content(lang: Language, report: &Report) -> Html {
    let period = |days: i64| match days {
        1 => lang.pick("Last day", "Último dia").to_owned(),
        _ => lang.pick(format!("{days} days"), format!("{days} dias")),
    };
    html! {
        div.overview {
            p.notice { (lang.pick(
                "Counts only, never what was asked for or written. They stay in this instance: feedme sends nothing to anybody.",
                "Só contagens, nunca o que foi pedido ou escrito. Elas ficam nesta instância: o feedme não envia nada a ninguém.",
            )) }
            nav.tabs aria-label=(lang.pick("Period", "Período")) {
                @for days in DAYS {
                    a href={ "/admin/overview?days=" (days) } aria-current=[(days == report.days).then_some("true")] {
                        (period(days))
                    }
                }
            }
            p.hint { (lang.pick(
                "Below each number is its change against the same time before: in percent, or as it was then if there were few.",
                "Embaixo de cada número está a mudança em relação ao mesmo tempo antes: em porcentagem, ou quanto era se eram poucos.",
            )) " " (since(lang, report)) }
            @if !report.counting {
                p.notice { (lang.pick(
                    "This instance counts nothing any more (FEEDME_OVERVIEW). What was counted is deleted as it gets old.",
                    "Esta instância não conta mais nada (FEEDME_OVERVIEW). O que foi contado é apagado conforme envelhece.",
                )) }
            }
            @if report.to_count > 0 {
                p.notice { (lang.pick(
                    format!("Past work is still being counted, in {} workspaces.", report.to_count),
                    format!("O trabalho passado ainda está sendo contado, em {} workspaces.", report.to_count),
                )) }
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
    let kinds = [
        (
            report.calls_since,
            lang.pick("Calls are counted since", "As chamadas são contadas desde"),
        ),
        (
            report.active_since,
            lang.pick("who is active since", "quem está ativo desde"),
        ),
        (
            report.work_since,
            lang.pick("cards since", "os cards desde"),
        ),
    ];
    let known: Vec<String> = kinds
        .into_iter()
        .filter_map(|(since, words)| Some(format!("{words} {}", since?.date(lang))))
        .collect();
    html! { @if report.calls_since.is_some() { (known.join(", ")) "." } }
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
    Cell::words(known.map_or("—".into(), |agents| grouped(lang, agents)))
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
    let title = lang.pick("Needs attention", "Precisa de atenção");
    panel(
        title,
        None,
        html! {
            @if report.attention.is_empty() {
                (empty_state(lang.pick("All is well", "Está tudo bem"), html! { (lang.pick(
                    "No errors that grew, no agent stuck on a refusal, no workspace near its limits.",
                    "Nenhum erro que cresceu, nenhum agente preso em uma recusa, nenhum workspace perto do limite.",
                )) }))
            } @else {
                ul.items { @for found in &report.attention { li { (one(lang, found)) } } }
            }
        },
    )
}

fn one(lang: Language, found: &Attention) -> Html {
    let before = |number: &Number| match number.before {
        Some(before) => {
            let before = grouped(lang, before);
            lang.pick(format!("{before} before"), format!("{before} antes"))
        }
        None => lang
            .pick("nothing to compare with", "sem com o que comparar")
            .into(),
    };
    match found {
        Attention::Failing {
            surface: on,
            operation,
            reason,
            calls,
        } => {
            let (now, before) = (grouped(lang, calls.now), before(calls));
            html! {
                p { (tag(surface(on))) " " (lang.pick(
                    html! { code { (operation) } " failed " (now) " times (" (before) ")." },
                    html! { code { (operation) } " falhou " (now) " vezes (" (before) ")." },
                )) }
                p.hint { (lang.pick(
                    html! { "The error is feedme's or its storage's: " code { (reason) } ". The server's log says more." },
                    html! { "O erro é do feedme ou do armazenamento: " code { (reason) } ". O log do servidor diz mais." },
                )) }
            }
        }
        Attention::Refusing {
            surface: on,
            operation,
            reason,
            calls,
        } => {
            let (now, before) = (grouped(lang, calls.now), before(calls));
            html! {
                p { (tag(surface(on))) " " (lang.pick(
                    html! { code { (operation) } " was refused " (now) " times with " code { (reason) } " (" (before) ")." },
                    html! { code { (operation) } " foi recusado " (now) " vezes com " code { (reason) } " (" (before) ")." },
                )) }
                p.hint { (lang.pick(
                    "More of its calls end like this than before: what it says to agents may not help them.",
                    "Mais chamadas terminam assim do que antes: o que ele diz aos agentes talvez não ajude.",
                )) }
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
            let (calls, at) = (grouped(lang, *calls), at.absolute(lang));
            html! {
                p { (tag(surface(on))) " " (lang.pick(
                    html! { (agent(name)) " was refused " code { (operation) } " with " code { (reason) } " " (calls) " times in an hour." },
                    html! { (agent(name)) " teve " code { (operation) } " recusado com " code { (reason) } " " (calls) " vezes em uma hora." },
                )) }
                p.hint { (lang.pick(
                    format!("It repeats what does not work. The hour began at {at}."),
                    format!("Ele repete o que não funciona. A hora começou em {at}."),
                )) }
            }
        }
        Attention::NearlyFull {
            workspace: slug,
            percent,
            bytes,
            limit,
        } => {
            let (bytes, limit) = (size(lang, *bytes), size(lang, *limit));
            html! {
                p { (lang.pick(
                    html! { (workspace(slug)) " uses " (percent) "% of its room for files." },
                    html! { (workspace(slug)) " usa " (percent) "% do espaço para arquivos." },
                )) }
                p.hint { (lang.pick(format!("{bytes} of {limit}."), format!("{bytes} de {limit}."))) }
            }
        }
        Attention::Limited {
            workspace: slug,
            times,
        } => {
            let times = grouped(lang, *times);
            html! {
                p { (lang.pick(
                    html! { "The agents of " (workspace(slug)) " were told to wait " (times) " times." },
                    html! { "Os agentes de " (workspace(slug)) " tiveram de esperar " (times) " vezes." },
                )) }
                p.hint { a href="/admin/usage?window=week" { (lang.pick("See who asks that much", "Ver quem pede tanto")) } }
            }
        }
    }
}

// ---- Who uses it ----

fn who(lang: Language, report: &Report) -> Html {
    let kind = |row: &Active| match row.kind {
        "workspaces" => "Workspaces",
        "users" => lang.pick("People", "Pessoas"),
        _ => lang.pick("Agents", "Agentes"),
    };
    let rows: Vec<_> = report
        .active
        .iter()
        .map(|row| {
            let today = Cell::words(grouped(lang, row.today));
            let cells = vec![today, count(lang, row.week), count(lang, row.new)];
            (about(html! { (kind(row)) }), cells)
        })
        .collect();
    let heads = [
        lang.pick("Active", "Ativos"),
        lang.pick("Today", "Hoje"),
        lang.pick("In 7 days", "Em 7 dias"),
        lang.pick("New in the period", "Novos no período"),
    ];
    let title = lang.pick("Who uses it", "Quem usa");

    let of = |value: fn(&overview::Day) -> i64| -> Vec<_> {
        let days = report.by_day.iter();
        days.filter_map(|day| Some((day.date?, value(day))))
            .collect()
    };
    let charts = [
        (
            lang.pick("Active workspaces", "Workspaces ativos"),
            of(|day| day.workspaces),
        ),
        (
            lang.pick("Active people", "Pessoas ativas"),
            of(|day| day.users),
        ),
        (
            lang.pick("Active agents", "Agentes ativos"),
            of(|day| day.agents),
        ),
        (
            lang.pick("Calls of agents", "Chamadas de agentes"),
            of(|day| day.calls),
        ),
    ];
    let mut by_day_heads = vec![lang.pick("Day (UTC)", "Dia (UTC)")];
    by_day_heads.extend(charts.iter().map(|(title, _)| *title));
    let by_day: Vec<_> = report
        .by_day
        .iter()
        .rev()
        .map(|day| {
            let date = day.date.map(|date| date.date(lang)).unwrap_or_default();
            let counts = [day.workspaces, day.users, day.agents, day.calls];
            let cells = counts.map(|count| Cell::words(grouped(lang, count)));
            (about(html! { (date) }), cells.into())
        })
        .collect();

    let growth: Vec<_> = [
        (
            lang.pick("Texts, with their history", "Textos, com o histórico"),
            report.texts,
        ),
        (lang.pick("Files", "Arquivos"), report.files),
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
    let growth_title = lang.pick("Data", "Dados");
    let growth_heads = [
        growth_title,
        lang.pick("Now", "Agora"),
        lang.pick("Grew in the period", "Cresceu no período"),
    ];
    panel(
        title,
        None,
        html! {
            (numbers_table(lang, title, &heads, &rows))
            div.charts { @for (title, days) in &charts { (days_chart(lang, title, days)) } }
            details {
                summary { (lang.pick("The same, day by day", "O mesmo, dia por dia")) }
                (numbers_table(lang, lang.pick("Day by day", "Dia por dia"), &by_day_heads, &by_day))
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
        (lang.pick("Created", "Criados"), steps.created),
        (lang.pick("Connected", "Conectados"), steps.connected),
        (
            lang.pick("Claimed a card", "Pegaram um card"),
            steps.claimed,
        ),
        (
            lang.pick("Completed a card", "Concluíram um card"),
            steps.completed,
        ),
    ]
    .into_iter()
    .map(|(name, number)| {
        let part = match number.now {
            _ if created == 0 => "—".into(),
            now => lang.pick(format!("{now} of {created}"), format!("{now} de {created}")),
        };
        (
            about(html! { (name) }),
            vec![count(lang, number), Cell::words(part)],
        )
    })
    .collect();
    let title = lang.pick("How far new agents got", "Até onde foram os agentes novos");
    let heads = [
        lang.pick("Step", "Passo"),
        lang.pick("Agents", "Agentes"),
        lang.pick("Of those created", "Dos criados"),
    ];
    html! {
        h3 { (title) }
        p.hint { (lang.pick(
            "Of the agents created in the period, within 30 days from then.",
            "Dos agentes criados no período, até 30 dias depois.",
        )) }
        (numbers_table(lang, title, &heads, &rows))
    }
}

// ---- Tools and commands ----

fn milliseconds(lang: Language, under: Option<u64>) -> Cell {
    Cell::words(match under {
        Some(under) if under < 1000 => format!("< {under} ms"),
        Some(under) => format!("< {} s", under / 1000),
        None => lang.pick("over 5 s", "mais de 5 s").into(),
    })
}

fn tools(lang: Language, report: &Report) -> Html {
    let title = lang.pick("MCP and command line", "MCP e linha de comando");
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
        lang.pick("What", "O quê"),
        lang.pick("Calls", "Chamadas"),
        lang.pick("Refused", "Recusadas"),
        lang.pick("Failed", "Falhas"),
        lang.pick("Half took", "Metade levou"),
        lang.pick("95 in 100 took", "95 de 100 levaram"),
        lang.pick("Answer, on average", "Resposta, em média"),
    ];
    let (first, rest) = rows.split_at(rows.len().min(12));
    let table = |rows| numbers_table(lang, title, &heads, rows);
    panel(
        title,
        None,
        html! {
            @if rows.is_empty() {
                (empty_state(lang.pick("No calls in this period", "Nenhuma chamada neste período"), html! {
                    (lang.pick("Counts appear here within a minute.", "As contagens aparecem aqui em até um minuto."))
                }))
            } @else {
                (table(first))
                @if !rest.is_empty() {
                    details {
                        summary { (lang.pick(format!("{} more", rest.len()), format!("Mais {}", rest.len()))) }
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
    let title = lang.pick("The slowest", "Os mais lentos");
    let heads = [
        lang.pick("What", "O quê"),
        lang.pick("95 in 100 took", "95 de 100 levaram"),
        lang.pick("Half took", "Metade levou"),
        lang.pick("Calls", "Chamadas"),
    ];
    let rows: Vec<_> = report
        .slowest()
        .into_iter()
        .map(|row| {
            let cells = vec![
                milliseconds(lang, row.most_under),
                milliseconds(lang, row.half_under),
                Cell::words(grouped(lang, row.calls.now)),
            ];
            (operation(&row.surface, &row.operation), cells)
        })
        .collect();
    html! {
        h3 { (title) }
        p.hint { (lang.pick(
            "However seldom they are used. Of a stream, only the time until it opens.",
            "Por menos que sejam usados. De um stream, só o tempo até abrir.",
        )) }
        (numbers_table(lang, title, &heads, &rows))
    }
}

fn refusals(lang: Language, report: &Report) -> Html {
    let title = lang.pick("Refusals met most", "Recusas mais encontradas");
    let heads = [
        lang.pick("What", "O quê"),
        lang.pick("Reason", "Motivo"),
        lang.pick("Times", "Vezes"),
        lang.pick("Agents", "Agentes"),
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
            p.hint { (lang.pick(
                "One that many agents meet again and again is a text of feedme's to improve. Agents are counted over 30 days at most.",
                "Uma que muitos agentes encontram toda hora é um texto do feedme a melhorar. Os agentes são contados em 30 dias, no máximo.",
            )) }
            (numbers_table(lang, title, &heads, &rows))
        }
    }
}

fn clients(lang: Language, report: &Report) -> Html {
    let title = lang.pick("Clients", "Clientes");
    let heads = [
        title,
        lang.pick("Calls", "Chamadas"),
        lang.pick("Agents", "Agentes"),
    ];
    let rows: Vec<_> = report
        .clients
        .iter()
        .map(|row| {
            let name = match row.client.as_str() {
                "" => html! { (lang.pick("does not say", "não diz")) },
                "other" => html! { (lang.pick("others", "outros")) },
                name => html! { (name) " " (row.version) },
            };
            let about = About {
                tag: Some(surface(&row.surface)),
                name,
            };
            let calls = Cell::words(grouped(lang, row.calls));
            (about, vec![calls, agents(lang, row.agents)])
        })
        .collect();
    let version = report.server_version;
    html! {
        h3 { (title) }
        p.hint { (lang.pick("As they name themselves.", "Como eles mesmos se chamam.")) }
        (numbers_table(lang, title, &heads, &rows))
        @if !report.old_command_lines.is_empty() {
            h3 { (lang.pick("Older command lines", "Linhas de comando antigas")) }
            p.hint { (lang.pick(
                format!("The server is {version}. These agents still ask with an older one."),
                format!("O servidor é {version}. Estes agentes ainda usam uma mais antiga."),
            )) }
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
                summary { (lang.pick(
                    format!("{count} tools and commands that nobody used"),
                    format!("{count} ferramentas e comandos que ninguém usou"),
                )) }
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
    let title = lang.pick("Work", "Trabalho");
    let took = |under: Option<i64>| match under {
        Some(minutes) if minutes < 60 => format!("< {minutes} min"),
        Some(minutes) if minutes < 1440 => format!("< {} h", minutes / 60),
        Some(1440) => lang.pick("< 1 day", "< 1 dia").into(),
        Some(minutes) => {
            let days = minutes / 1440;
            lang.pick(format!("< {days} days"), format!("< {days} dias"))
        }
        None => lang.pick("over 7 days", "mais de 7 dias").into(),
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
        "Workspace",
        lang.pick("Cards created", "Cards criados"),
        lang.pick("Claimed", "Pegos"),
        lang.pick("Completed", "Concluídos"),
        lang.pick("Claims expired", "Claims expirados"),
        lang.pick("Half done in", "Metade pronta em"),
    ];
    let hint = lang.pick(
        "Days are whole, in UTC, and counted every ten minutes. The time is from a card's last claim until it was done.",
        "Os dias são inteiros, em UTC, e contados a cada dez minutos. O tempo é do último claim de um card até ele ficar pronto.",
    );
    panel(
        title,
        Some(hint),
        html! {
            @if rows.is_empty() {
                (empty_state(lang.pick("No work in this period", "Nenhum trabalho neste período"), html! {
                    (lang.pick("Cards that agents claim and complete are counted here.", "Os cards que os agentes pegam e concluem são contados aqui."))
                }))
            } @else {
                (numbers_table(lang, title, &heads, &rows))
            }
        },
    )
}
