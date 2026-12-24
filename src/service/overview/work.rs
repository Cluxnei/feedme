//! What came of it: cards and agents, counted out of the events, and the numbers of each day.
//!
//! One workspace at a time, from the events in its file and into the platform's tables.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{Connection, OptionalExtension};
use serde_json::json;

use super::super::usage::hour_now;
use super::super::{query_all, upkeep};
use super::counting::{OTHER, ROWS_WITH_CLIENT, Times, UNDER};
use super::{AGENT_DAYS_KEPT, DAYS_KEPT, HOURS_KEPT_FOR_DAYS};
use crate::db::PlatformTx;
use crate::time::Timestamp;
use crate::{App, Result};

/// Events read at a time, so that a long history is counted beside the requests and not before them.
pub const BATCH: usize = 500;

/// From claim to done, in minutes. What takes longer is `took_longer`.
pub(super) const TOOK: [(i64, &str); 6] = [
    (15, "took_under_15"),
    (60, "took_under_60"),
    (240, "took_under_240"),
    (1440, "took_under_1440"),
    (4320, "took_under_4320"),
    (10080, "took_under_10080"),
];
pub(super) const TOOK_LONGER: &str = "took_longer";

fn took(from: Timestamp, to: Timestamp) -> &'static str {
    let minutes = (to.0 - from.0) / 60_000;
    let bucket = TOOK.iter().find(|(under, _)| minutes < *under);
    bucket.map_or(TOOK_LONGER, |(_, name)| name)
}

/// The last event of each workspace that is counted.
fn counted_to(connection: &Connection) -> Result<HashMap<String, i64>> {
    let sql = "SELECT workspace_id, event_id FROM overview_read";
    let rows = query_all(connection, sql, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.into_iter().collect())
}

/// Those with events that are not counted yet, and the last one that is. One whose file does not open is not
/// among them.
fn pending(app: &App, among: impl Iterator<Item = String>) -> Result<Vec<(String, i64)>> {
    let counted = app.platform_read(counted_to)?;
    let to = |id: &str| counted.get(id).copied().unwrap_or(0);
    let mut pending = Vec::new();
    for id in among {
        match upkeep::look(app, &id) {
            Ok(waits) if waits.last_event > to(&id) => pending.push((id.clone(), to(&id))),
            Ok(_) => {}
            Err(error) => tracing::debug!("the events of workspace {id} are not counted: {error}"),
        }
    }
    Ok(pending)
}

/// How many have more than the few that come between two times: a past that is still being counted.
pub(super) fn far_behind(app: &App) -> Result<i64> {
    let mut found = 0;
    for (id, counted) in pending(app, upkeep::active(app)?.into_iter())? {
        let more = app.upkeep_read(&id, |connection| {
            let sql = "SELECT EXISTS (SELECT 1 FROM events WHERE id > ?1 LIMIT 1 OFFSET ?2)";
            Ok(connection.query_row(sql, (counted, BATCH as i64), |row| row.get::<_, bool>(0))?)
        });
        found += i64::from(more.unwrap_or(false));
    }
    Ok(found)
}

struct Seen {
    id: i64,
    verb: String,
    subject_type: String,
    subject: String,
    agent: Option<String>,
    at: Timestamp,
}

#[derive(Clone, Copy)]
enum Step {
    Created,
    Connected,
    Claimed,
    Completed,
}

/// Counts what is new in the events: at most `BATCH` of them in one step, calling `rest` between two. False
/// from it stops there, and the next time goes on.
pub fn tally(app: &App, mut rest: impl FnMut() -> bool) -> Result<()> {
    if !app.counting().is_on() {
        return Ok(());
    }
    let pending = pending(app, upkeep::round(app, upkeep::active(app)?))?;
    for (workspace, _) in upkeep::round(app, &pending) {
        while count_some(app, workspace)? {
            if !rest() {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// Whether there may be more.
fn count_some(app: &App, workspace: &str) -> Result<bool> {
    let oldest = Timestamp::now().0 / 86_400_000 - DAYS_KEPT;
    let mut cards: BTreeMap<(i64, &str), i64> = BTreeMap::new();
    let mut steps: Vec<(String, Step, i64)> = Vec::new();
    let from = app.platform_read(|connection| read_to(connection, workspace))?;
    let (last, many) = app.upkeep_read(workspace, |connection| {
        let events = query_all(
            connection,
            "SELECT id, verb, subject_type, subject_id, iif(actor_kind = 'agent', actor_id, NULL), created_at
             FROM events WHERE id > ?1 ORDER BY id LIMIT ?2",
            (from, BATCH as i64),
            |row| {
                Ok(Seen {
                    id: row.get(0)?,
                    verb: row.get(1)?,
                    subject_type: row.get(2)?,
                    subject: row.get(3)?,
                    agent: row.get(4)?,
                    at: row.get(5)?,
                })
            },
        )?;
        let mut claimed = connection.prepare_cached(
            "SELECT created_at FROM events
             WHERE project_id = ?1 AND subject_id = ?2 AND id < ?3 AND verb = 'claimed'
             ORDER BY id DESC LIMIT 1",
        )?;
        for event in &events {
            let (hour, day) = (event.at.0 / 3_600_000, event.at.0 / 86_400_000);
            let mut step = |agent: &str, step| steps.push((agent.to_owned(), step, hour));
            let what = match (event.subject_type.as_str(), event.verb.as_str()) {
                ("agent", "created") => {
                    step(&event.subject, Step::Created);
                    continue;
                }
                ("agent", "connected") => {
                    step(&event.subject, Step::Connected);
                    continue;
                }
                ("card", "created") => "created",
                ("card", "claimed") => "claimed",
                ("card", "completed") => "completed",
                ("card", "claim_expired") => "expired",
                _ => continue,
            };
            if let Some(agent) = &event.agent {
                match what {
                    "claimed" => step(agent, Step::Claimed),
                    "completed" => step(agent, Step::Completed),
                    _ => {}
                }
            }
            if day <= oldest {
                continue;
            }
            *cards.entry((day, what)).or_default() += 1;
            if what == "completed" {
                let since: Option<Timestamp> = claimed
                    .query_row((workspace, &event.subject, event.id), |row| row.get(0))
                    .optional()?;
                if let Some(since) = since {
                    *cards.entry((day, took(since, event.at))).or_default() += 1;
                }
            }
        }
        let last = events.last().map_or(from, |event| event.id);
        Ok((last, events.len() == BATCH))
    })?;
    if last == from {
        return Ok(false);
    }
    app.platform_write(|tx| {
        // Another process may have counted the same meanwhile.
        let there = read_to(tx, workspace)?;
        if there != from {
            return Ok(());
        }
        tx.execute(
            "INSERT INTO overview_read (workspace_id, event_id) VALUES (?1, ?2)
             ON CONFLICT DO UPDATE SET event_id = excluded.event_id",
            (workspace, last),
        )?;
        for ((day, what), count) in &cards {
            tx.prepare_cached(
                "INSERT INTO overview_work (workspace_id, day, what, cards) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT DO UPDATE SET cards = cards + excluded.cards",
            )?
            .execute((workspace, day, what, count))?;
        }
        for (agent, step, hour) in &steps {
            keep_step(tx, workspace, agent, *step, *hour)?;
        }
        Ok(())
    })?;
    Ok(many)
}

fn read_to(connection: &Connection, workspace: &str) -> Result<i64> {
    let sql = "SELECT event_id FROM overview_read WHERE workspace_id = ?1";
    let found = connection.query_row(sql, [workspace], |row| row.get(0));
    Ok(found.optional()?.unwrap_or(0))
}

/// What an agent does long after it was created is not a step of its start.
fn keep_step(tx: &PlatformTx, workspace: &str, agent: &str, step: Step, hour: i64) -> Result<()> {
    let sql = match step {
        Step::Created => {
            tx.prepare_cached(
                "INSERT INTO overview_agent_steps (agent_id, workspace_id, created) VALUES (?1, ?2, ?3)
                 ON CONFLICT DO NOTHING",
            )?
            .execute((agent, workspace, hour))?;
            return Ok(());
        }
        Step::Connected => {
            "UPDATE overview_agent_steps SET connected = ?2
             WHERE agent_id = ?1 AND connected IS NULL AND ?2 - created <= ?3"
        }
        // Agents of before connections were kept have none.
        Step::Claimed => {
            "UPDATE overview_agent_steps SET claimed = ?2, connected = coalesce(connected, ?2)
             WHERE agent_id = ?1 AND claimed IS NULL AND ?2 - created <= ?3"
        }
        Step::Completed => {
            "UPDATE overview_agent_steps SET completed = ?2, connected = coalesce(connected, ?2),
                 claimed = coalesce(claimed, ?2)
             WHERE agent_id = ?1 AND completed IS NULL AND ?2 - created <= ?3"
        }
    };
    tx.prepare_cached(sql)?
        .execute((agent, hour, AGENT_DAYS_KEPT * 24))?;
    Ok(())
}

// ---- The numbers of a day, and what is too old ----

/// Writes down the numbers of the days since the last time, adds up the hours of old days, and deletes what
/// was kept long enough. That goes on when nothing is counted any more.
pub fn tidy(app: &App) -> Result<()> {
    tidy_at(app, hour_now())
}

pub(super) fn tidy_at(app: &App, hour: i64) -> Result<()> {
    if app.counting().is_on() {
        write_days(app, hour)?;
    }
    add_up_hours(app, hour)?;
    let still = pending(app, upkeep::round(app, upkeep::active(app)?))?;
    if app.is_stopping() {
        // Some may be missing there, and what is deleted below is what is not in it.
        return Ok(());
    }
    let still: Vec<String> = still.into_iter().map(|(id, _)| id).collect();
    app.platform_write(|tx| {
        let day = hour.div_euclid(24);
        let (oldest, oldest_of_agents) = (day - DAYS_KEPT, day - AGENT_DAYS_KEPT);
        tx.execute("DELETE FROM overview_calls WHERE hour < ?1", [oldest * 24])?;
        tx.execute("DELETE FROM overview_times WHERE hour < ?1", [oldest * 24])?;
        tx.execute("DELETE FROM overview_work WHERE day < ?1", [oldest])?;
        tx.execute("DELETE FROM overview_days WHERE day < ?1", [oldest])?;
        let hours = hour - AGENT_DAYS_KEPT * 24;
        tx.execute(
            "DELETE FROM overview_agent_refusals WHERE hour < ?1",
            [hours],
        )?;
        tx.execute(
            "DELETE FROM overview_agent_clients WHERE last_hour < ?1",
            [hours],
        )?;
        // Whole days, whose numbers are written down. Not while a first count of the events goes on.
        tx.execute(
            "DELETE FROM overview_agent_steps
             WHERE created < ?1 AND workspace_id NOT IN (SELECT value FROM json_each(?2))",
            (oldest_of_agents * 24, json!(still).to_string()),
        )?;
        Ok(())
    })
}

/// Brings the numbers of today up to now, for who looks at them.
pub fn today(app: &App) -> Result<()> {
    if app.counting().is_on() {
        write_days(app, hour_now())?;
    }
    Ok(())
}

/// Read beside the writer, and written in one go.
fn write_days(app: &App, hour: i64) -> Result<()> {
    let today = hour.div_euclid(24);
    let days: Vec<(i64, String, i64)> = app.platform_read(|connection| {
        let mut days = Vec::new();
        let last: Option<i64> = connection.query_row(
            "SELECT max(day) FROM overview_days WHERE name = 'active_agents'",
            [],
            |row| row.get(0),
        )?;
        // The last one was not over.
        let first = last.unwrap_or(0).max(today - AGENT_DAYS_KEPT + 1);
        // `usage` may begin later than that.
        let begun: Option<i64> =
            connection.query_row("SELECT min(hour) / 24 FROM usage", [], |row| row.get(0))?;
        for day in first.max(begun.unwrap_or(today))..=today {
            for (name, length) in [("active", 1), ("week", 7)] {
                let mut active: BTreeMap<String, i64> =
                    ["agents", "users", "workspaces"].map(|kind| (kind.into(), 0)).into();
                active.extend(query_all(
                    connection,
                    "SELECT kind || 's', count(DISTINCT id) FROM usage_days
                     WHERE day BETWEEN ?1 AND ?2 AND kind <> 'address' AND requests > 0 GROUP BY 1",
                    (day + 1 - length, day),
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?);
                days.extend(active.into_iter().map(|(kind, n)| (day, format!("{name}_{kind}"), n)));
            }
        }
        let steps = query_all(
            connection,
            "SELECT created / 24, count(*), count(connected), count(claimed), count(completed)
             FROM overview_agent_steps GROUP BY 1",
            [],
            |row| {
                let day: i64 = row.get(0)?;
                let names = ["created", "connected", "claimed", "completed"];
                let mut found = Vec::new();
                for (at, name) in names.into_iter().enumerate() {
                    found.push((day, format!("agents_{name}"), row.get(at + 1)?));
                }
                Ok(found)
            },
        )?;
        days.extend(steps.into_iter().flatten());
        let (texts, files): (i64, i64) = connection.query_row(
            "SELECT coalesce(sum(bytes - coalesce(files, 0)), 0), coalesce(sum(files), 0)
             FROM usage_storage s
             WHERE hour = (SELECT max(hour) FROM usage_storage n WHERE n.workspace_id = s.workspace_id)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        days.push((today, "bytes_texts".into(), texts));
        days.push((today, "bytes_files".into(), files));
        Ok(days)
    })?;
    app.platform_write(|tx| {
        let mut set = tx.prepare_cached(
            "INSERT INTO overview_days (day, name, value) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET value = excluded.value WHERE value <> excluded.value",
        )?;
        for (day, name, value) in &days {
            set.execute((day, name, value))?;
        }
        Ok(())
    })
}

/// Makes one hour of each day that is old enough, and few enough rows.
fn add_up_hours(app: &App, hour: i64) -> Result<()> {
    let old = (hour.div_euclid(24) - HOURS_KEPT_FOR_DAYS) * 24;
    if !app.counting().first_today(hour.div_euclid(24)) {
        return Ok(());
    }
    let days: Vec<i64> = app.platform_read(|connection| {
        query_all(
            connection,
            "SELECT DISTINCT hour / 24 FROM overview_times WHERE hour < ?1 AND hour % 24 > 0",
            [old],
            |row| row.get(0),
        )
    })?;
    for day in days {
        app.platform_write(|tx| {
            add_up_calls(tx, day * 24)?;
            add_up_times(tx, day * 24)
        })?;
    }
    Ok(())
}

fn add_up_calls(tx: &PlatformTx, first: i64) -> Result<()> {
    type Row = ([String; 6], [i64; 3]);
    let mut rows: Vec<Row> = query_all(
        tx,
        "SELECT surface, operation, client, version, outcome, reason, sum(calls), sum(bytes), max(largest)
         FROM overview_calls WHERE hour BETWEEN ?1 AND ?1 + 23 GROUP BY 1, 2, 3, 4, 5, 6
         ORDER BY sum(calls) DESC",
        [first],
        |row| {
            let mut key: [String; 6] = Default::default();
            for (at, part) in key.iter_mut().enumerate() {
                *part = row.get(at)?;
            }
            Ok((key, [row.get(6)?, row.get(7)?, row.get(8)?]))
        },
    )?;
    let mut added: HashMap<[String; 6], [i64; 3]> = HashMap::new();
    for (at, (mut key, [calls, bytes, largest])) in rows.drain(..).enumerate() {
        if at >= ROWS_WITH_CLIENT as usize && !key[2].is_empty() {
            (key[2], key[3]) = (OTHER.into(), String::new());
        }
        let sum = added.entry(key).or_default();
        *sum = [sum[0] + calls, sum[1] + bytes, sum[2].max(largest)];
    }
    tx.execute(
        "DELETE FROM overview_calls WHERE hour BETWEEN ?1 AND ?1 + 23",
        [first],
    )?;
    let mut add = tx.prepare_cached(
        "INSERT INTO overview_calls
             (hour, surface, operation, client, version, outcome, reason, calls, bytes, largest)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    for (key, [calls, bytes, largest]) in &added {
        let [surface, operation, client, version, outcome, reason] = key;
        add.execute((
            first, surface, operation, client, version, outcome, reason, calls, bytes, largest,
        ))?;
    }
    Ok(())
}

/// `sum(under_1), sum(under_2), …`
pub(super) fn sums_of_times() -> String {
    let columns = UNDER.iter().map(|under| format!("sum(under_{under}), "));
    columns.collect::<String>() + "sum(longer)"
}

pub(super) fn times_from(row: &rusqlite::Row, first: usize) -> rusqlite::Result<Times> {
    let mut times = Times::default();
    for (at, count) in times.iter_mut().enumerate() {
        *count = row.get(first + at)?;
    }
    Ok(times)
}

fn add_up_times(tx: &PlatformTx, first: i64) -> Result<()> {
    let sums = sums_of_times();
    let rows: Vec<(String, String, Times)> = query_all(
        tx,
        &format!(
            "SELECT surface, operation, {sums} FROM overview_times
             WHERE hour BETWEEN ?1 AND ?1 + 23 GROUP BY 1, 2"
        ),
        [first],
        |row| Ok((row.get(0)?, row.get(1)?, times_from(row, 2)?)),
    )?;
    tx.execute(
        "DELETE FROM overview_times WHERE hour BETWEEN ?1 AND ?1 + 23",
        [first],
    )?;
    for (surface, operation, times) in &rows {
        super::counting::add_times(tx, first, surface, operation, times)?;
    }
    Ok(())
}
