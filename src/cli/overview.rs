//! `feedme admin overview` as text. With `--json` it is the report as it is.

use std::fmt::Write;

use crate::service::overview::{Attention, Number, Report};

pub fn text(report: &Report) -> String {
    let mut out = String::new();
    // Writing to a String cannot fail.
    let _ = write(&mut out, report);
    out
}

/// `140 (+12%)`, `2 (1 before)`, or alone when there is nothing to compare with.
fn number(number: Number) -> String {
    let now = number.now;
    match (number.percent(), number.before) {
        // None now and none then: a zero says it all.
        (None, Some(0)) if now == 0 => now.to_string(),
        (Some(percent), _) => format!("{now} ({percent:+}%)"),
        (None, Some(before)) => format!("{now} ({before} before)"),
        (None, None) => now.to_string(),
    }
}

fn agents(known: Option<i64>) -> String {
    known.map_or("-".into(), |agents| agents.to_string())
}

fn milliseconds(under: Option<u64>) -> String {
    under.map_or(">5000 ms".into(), |under| format!("<{under} ms"))
}

fn table(out: &mut String, heads: &[&str], rows: &[Vec<String>]) -> std::fmt::Result {
    let width = |at: usize| {
        let cells = rows.iter().map(|row| row[at].chars().count());
        cells.chain([heads[at].len()]).max().unwrap_or(0)
    };
    let widths: Vec<usize> = (0..heads.len()).map(width).collect();
    let heads: Vec<String> = heads.iter().map(ToString::to_string).collect();
    for row in std::iter::once(&heads).chain(rows) {
        let mut line = String::new();
        for (cell, width) in row.iter().zip(&widths) {
            write!(line, "{cell:<width$}  ")?;
        }
        writeln!(out, "  {}", line.trim_end())?;
    }
    Ok(())
}

fn write(out: &mut String, report: &Report) -> std::fmt::Result {
    let (from, to) = (report.from.rfc3339(), report.to.rfc3339());
    writeln!(out, "{} days, from {from} to {to}", report.days)?;
    if !report.counting {
        writeln!(
            out,
            "this instance counts nothing any more (FEEDME_OVERVIEW): what was counted is deleted as it gets old"
        )?;
    }
    match report.calls_since {
        Some(since) => writeln!(out, "calls are counted since {}", since.rfc3339())?,
        None => writeln!(out, "no call was counted yet")?,
    }
    if report.to_count > 0 {
        writeln!(
            out,
            "workspaces with past work that the server is still counting: {}",
            report.to_count
        )?;
    }

    writeln!(out, "\nneeds attention:")?;
    if report.attention.is_empty() {
        writeln!(out, "  nothing")?;
    }
    for attention in &report.attention {
        let line = match attention {
            Attention::Closed { workspace } => {
                format!("workspace {workspace} does not open: see `feedme admin status`")
            }
            Attention::Failing {
                surface,
                operation,
                reason,
                calls,
            } => {
                format!(
                    "{surface} {operation} failed ({reason}): {}",
                    number(*calls)
                )
            }
            Attention::Refusing {
                surface,
                operation,
                reason,
                calls,
            } => {
                format!(
                    "{surface} {operation} is refused with {reason} more than usual: {}",
                    number(*calls)
                )
            }
            Attention::Looping {
                agent,
                surface,
                operation,
                reason,
                calls,
                at,
            } => format!(
                "agent {agent} was refused {surface} {operation} with {reason} {calls} times in the hour of {}",
                at.rfc3339()
            ),
            Attention::NearlyFull {
                workspace, percent, ..
            } => {
                format!("workspace {workspace} has {percent}% of its room for files in use")
            }
            Attention::Limited { workspace, times } => {
                format!("the agents of workspace {workspace} were told to wait {times} times")
            }
        };
        writeln!(out, "  {line}")?;
    }

    writeln!(out, "\nactive:")?;
    let rows: Vec<_> = report
        .active
        .iter()
        .map(|row| {
            vec![
                row.kind.into(),
                row.today.to_string(),
                number(row.week),
                number(row.new),
            ]
        })
        .collect();
    table(out, &["", "today", "7 days", "new"], &rows)?;
    let steps = &report.steps;
    writeln!(
        out,
        "\nnew agents: created {}, connected {}, first claim {}, first card done {}",
        number(steps.created),
        number(steps.connected),
        number(steps.claimed),
        number(steps.completed)
    )?;
    let kb = |bytes: Number| Number {
        now: bytes.now / 1024,
        before: bytes.before.map(|before| before / 1024),
    };
    writeln!(
        out,
        "KB of texts {}, of files {}",
        number(kb(report.texts)),
        number(kb(report.files))
    )?;

    writeln!(out, "\ntools, commands and routes:")?;
    let rows: Vec<_> = report
        .operations
        .iter()
        .map(|row| {
            vec![
                format!("{} {}", row.surface, row.operation),
                number(row.calls),
                number(row.refused),
                number(row.failed),
                milliseconds(row.half_under),
                milliseconds(row.most_under),
                row.answer.map_or("-".into(), |bytes| bytes.to_string()),
            ]
        })
        .collect();
    table(
        out,
        &[
            "",
            "calls",
            "refused",
            "failed",
            "half",
            "95%",
            "answer, bytes",
        ],
        &rows,
    )?;

    writeln!(out, "\nthe slowest, however seldom used:")?;
    let rows: Vec<_> = report
        .slowest()
        .into_iter()
        .map(|row| {
            vec![
                format!("{} {}", row.surface, row.operation),
                milliseconds(row.most_under),
                milliseconds(row.half_under),
                row.calls.now.to_string(),
            ]
        })
        .collect();
    table(out, &["", "95%", "half", "calls"], &rows)?;

    writeln!(out, "\nrefusals and failures met most:")?;
    let rows: Vec<_> = report
        .refusals
        .iter()
        .map(|row| {
            vec![
                format!("{} {}", row.surface, row.operation),
                row.reason.clone(),
                number(row.calls),
                agents(row.agents),
            ]
        })
        .collect();
    table(out, &["", "reason", "times", "agents"], &rows)?;

    writeln!(out, "\nnever used:")?;
    for row in &report.unused {
        writeln!(
            out,
            "  {} {}",
            crate::service::overview::surface_name(row.surface),
            row.operation
        )?;
    }

    writeln!(out, "\nclients:")?;
    let rows: Vec<_> = report
        .clients
        .iter()
        .map(|row| {
            let name = if row.client.is_empty() {
                "does not say"
            } else {
                &row.client
            };
            vec![
                format!("{} {name} {}", row.surface, row.version),
                row.calls.to_string(),
                agents(row.agents),
            ]
        })
        .collect();
    table(out, &["", "calls", "agents"], &rows)?;
    for old in &report.old_command_lines {
        writeln!(
            out,
            "  {} has an old command line: {}",
            old.agent, old.version
        )?;
    }

    writeln!(out, "\nwork:")?;
    let rows: Vec<_> = report
        .work
        .iter()
        .map(|row| {
            let took = match (row.done_from_a_claim, row.half_done_under) {
                (0, _) => "-".into(),
                (_, Some(minutes)) => format!("<{minutes} min"),
                (_, None) => "longer".into(),
            };
            vec![
                row.workspace.clone(),
                number(row.created),
                number(row.claimed),
                number(row.completed),
                number(row.expired),
                took,
            ]
        })
        .collect();
    table(
        out,
        &[
            "",
            "created",
            "claimed",
            "completed",
            "expired",
            "half took",
        ],
        &rows,
    )
}
