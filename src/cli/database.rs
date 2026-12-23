//! `feedme admin database`: what `/admin/database` shows, for who is at the server.

use crate::db::watch::Spread;
use crate::service::database::{Report, Warning, nine_in_ten};
use crate::time::Timestamp;

const SHOWN: usize = 15;
const WIDTH: usize = 100;
/// The server keeps its counts every minute.
const OLD: i64 = 3 * 60;

pub fn show(report: &Report, json: bool) -> anyhow::Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(report)?);
        return Ok(());
    }
    if report.counting {
        let old = report.seconds_old();
        println!(
            "counted by the server since it started, as of {} ago",
            minutes(old)
        );
        if old > OLD {
            println!(
                "  it saves this every minute: it is stopped, cannot write, or no longer counts"
            );
        }
    } else {
        println!(
            "no counts: no server has kept any here, or FEEDME_WATCH_DATABASE is off. Sizes only"
        );
    }
    println!("\nwhat is wrong:");
    if report.warnings.is_empty() {
        println!("  nothing that asks for anything");
    }
    for warning in &report.warnings {
        let file = warning
            .file()
            .map_or(String::new(), |file| format!(" ({file})"));
        println!("  - {}{file}", words(warning));
    }
    for file in &report.files {
        let facts = &file.facts;
        let of = file
            .workspace
            .as_ref()
            .map(|slug| format!(", of the workspace {slug}"));
        println!("\n{}{}:", file.name, of.unwrap_or_default());
        println!(
            "  size {}, of which {} empty",
            size(facts.bytes),
            size(facts.free_bytes)
        );
        if let Some(more) = facts.a_day.and_then(|more| u64::try_from(more).ok()) {
            println!("  grows {} a day", size(more));
        }
        if let Some(free) = facts.disk_free {
            println!("  left on the disk {}", size(free));
        }
        let waiting = facts.log_waiting_bytes.map_or(String::new(), |bytes| {
            format!(", {} not in the file yet", size(bytes))
        });
        println!("  write-ahead log {}{waiting}", size(facts.log_bytes));
        if report.counting {
            let writer = &file.writer;
            println!(
                "  {} changes: waited {}; took {}",
                writer.held.count,
                spread(&writer.waited),
                spread(&writer.held)
            );
            println!("  reading at once, at most: {}", file.most_reading);
        }
    }
    if !report.tables.is_empty() {
        let old = report.tables_at.map_or(String::new(), |at| {
            let seconds = (Timestamp::now().0 - at) / 1000;
            format!(", as of {} ago", minutes(seconds))
        });
        println!("\nlargest tables and indexes{old}:");
        for table in &report.tables {
            let of = table
                .index_of
                .as_ref()
                .map(|of| format!(" (index of {of})"))
                .unwrap_or_default();
            println!("{:>10}  {}{of}", size(table.bytes), table.name);
        }
    }
    if !report.statements.is_empty() {
        println!("\n   times   total-ms  mean-ms  9-in-10-ms  worst-ms  rows  statement");
        for statement in report.statements.iter().take(SHOWN) {
            let time = &statement.time;
            let most = nine_in_ten(time).map_or("-".into(), |us| format!("<{}", us as f64 / 1e3));
            let sql: String = statement.sql.chars().take(WIDTH).collect();
            println!(
                "{:>8} {:>10.1} {:>8.2} {most:>11} {:>9.2} {:>5}  {sql}",
                time.count,
                ms(time.total_ns),
                ms(time.mean_ns()),
                ms(time.worst_ns),
                statement.rows / time.count.max(1),
            );
        }
        println!("--json has all of them, whole");
    }
    Ok(())
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

fn minutes(seconds: i64) -> String {
    match seconds {
        ..120 => format!("{} s", seconds.max(0)),
        120..7200 => format!("{} min", seconds / 60),
        _ => format!("{} h", seconds / 3600),
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        ..1_048_576 => format!("{} KB", bytes / 1024),
        1_048_576..1_073_741_824 => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.1} GB", bytes as f64 / 1_073_741_824.0),
    }
}

fn spread(spread: &Spread) -> String {
    format!(
        "{:.1} ms on average, {:.0} at worst",
        ms(spread.mean_ns()),
        ms(spread.worst_ns)
    )
}

fn words(warning: &Warning) -> String {
    match warning {
        Warning::DoesNotOpen { workspace, why, .. } => {
            format!(
                "the workspace {workspace} does not open: {why}. With feedme stopped, put its file back from a backup: \
                 see docs/operations.md, \"A workspace that does not open\""
            )
        }
        Warning::DiskFull { days, free, .. } => {
            format!(
                "the disk will be full in {days} days, with {} left",
                size(*free)
            )
        }
        Warning::DiskLow { free, .. } => format!("the disk is almost full: {} left", size(*free)),
        Warning::LogLarge { bytes, .. } => {
            format!(
                "the write-ahead log does not shrink: {}, where 4 MB is usual",
                size(*bytes)
            )
        }
        Warning::BecameSlow { sql, ns, before_ns } => {
            format!(
                "a statement became slow, {:.0} ms on average where it took {:.1}: {sql}",
                ms(*ns),
                ms(*before_ns)
            )
        }
        Warning::WritersWait { worst_ns, .. } => {
            format!(
                "changes wait for each other: one waited {:.1} s in the last minutes",
                ms(*worst_ns) / 1e3
            )
        }
        Warning::FreePages { bytes, .. } => {
            format!(
                "much of the file is empty: a VACUUM gives {} back to the disk",
                size(*bytes)
            )
        }
    }
}
