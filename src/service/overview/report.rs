//! The counts put together, for people.

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::Connection;
use serde::Serialize;

use super::super::access::{Actor, require_instance_admin};
use super::super::usage::hour_now;
use super::super::{query_all, upkeep};
use super::counting::{Times, UNDER, surface_name};
use super::work::{TOOK, TOOK_LONGER, far_behind, sums_of_times, times_from};
use super::{AGENT_DAYS_KEPT, DAYS_KEPT};
use crate::operation::{Operation, Surface};
use crate::time::Timestamp;
use crate::{App, Error, Result};

/// The periods that /admin/overview offers, in days.
pub const DAYS: [i64; 4] = [1, 7, 30, 90];

/// The least that is worth somebody's attention: a small instance where all is well has nothing.
const FAILURES: i64 = 5;
const REFUSALS: i64 = 20;
/// Refusals of one agent, of one thing for one reason, in one hour.
const LOOP: i64 = 20;
const LIMITED: i64 = 10;
/// Percent of the room for files.
const NEARLY_FULL: i64 = 80;
/// At most this many of anything that grows with who uses the instance.
const LISTED: i64 = 50;

/// How many, and how many in the period of the same length before. None if counting began after that did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Number {
    pub now: i64,
    pub before: Option<i64>,
}

impl Number {
    /// The change in percent. None where it says nothing: nothing to compare with, or tiny numbers.
    pub fn percent(self) -> Option<i64> {
        const ENOUGH: i64 = 20;
        let before = self.before.filter(|before| *before >= ENOUGH)?;
        Some(((self.now - before) as f64 * 100.0 / before as f64).round() as i64)
    }
}

/// What somebody should look at, the worst first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum Attention {
    /// Its file is damaged or gone, and nobody can use it.
    Closed { workspace: String },
    /// It is our fault, and more often than before.
    Failing {
        surface: String,
        operation: String,
        reason: String,
        calls: Number,
    },
    /// Refused for one reason, many times and a larger part of the calls than before.
    Refusing {
        surface: String,
        operation: String,
        reason: String,
        calls: Number,
    },
    /// One agent, refused the same again and again within an hour.
    Looping {
        /// `workspace/agent`
        agent: String,
        surface: String,
        operation: String,
        reason: String,
        /// In the worst hour.
        calls: i64,
        at: Timestamp,
    },
    NearlyFull {
        workspace: String,
        percent: i64,
        bytes: i64,
        limit: i64,
    },
    /// Its agents were told to wait.
    Limited { workspace: String, times: i64 },
}

#[derive(Debug, Clone, Serialize)]
pub struct Active {
    /// `workspaces`, `users` or `agents`
    pub kind: &'static str,
    pub today: i64,
    /// Seven days up to today, and the seven before.
    pub week: Number,
    /// Created in the period.
    pub new: Number,
}

/// One day of a chart.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Day {
    pub date: Option<Timestamp>,
    pub workspaces: i64,
    pub users: i64,
    pub agents: i64,
    pub calls: i64,
    pub refused: i64,
    pub failed: i64,
}

/// Of the agents created in the period: how many got as far as each step, within 30 days.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Steps {
    pub created: Number,
    pub connected: Number,
    pub claimed: Number,
    pub completed: Number,
}

#[derive(Debug, Clone, Serialize)]
pub struct OperationRow {
    pub surface: String,
    pub operation: String,
    pub calls: Number,
    pub refused: Number,
    pub failed: Number,
    /// In milliseconds: half of the calls, and 95 of 100, took less. None if it is more than all we tell apart.
    pub half_under: Option<u64>,
    pub most_under: Option<u64>,
    /// Bytes of an answer of MCP, on average and at most.
    pub answer: Option<i64>,
    pub largest: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Refused {
    pub surface: String,
    pub operation: String,
    pub reason: String,
    pub calls: Number,
    /// How many agents it happened to, in the last 30 days of the period.
    /// None if it is not known, as of a token that was not accepted.
    pub agents: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Unused {
    pub surface: Surface,
    pub operation: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientRow {
    pub surface: String,
    /// As it calls itself. Empty if it does not say.
    pub client: String,
    pub version: String,
    pub calls: i64,
    /// None if it is not known whose they are, as of calls that do not say from what client.
    pub agents: Option<i64>,
}

/// An agent whose command line is older than the server.
#[derive(Debug, Clone, Serialize)]
pub struct Old {
    pub agent: String,
    pub version: String,
    pub last: Timestamp,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkRow {
    pub workspace: String,
    pub created: Number,
    pub claimed: Number,
    pub completed: Number,
    pub expired: Number,
    /// Of those completed, the ones that somebody had claimed.
    pub done_from_a_claim: i64,
    /// Half of them took less than this from their last claim, in minutes. None if it is more than all we
    /// tell apart.
    pub half_done_under: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub days: i64,
    pub from: Timestamp,
    pub to: Timestamp,
    /// Whether anything is being counted.
    pub counting: bool,
    /// From when there are counts of calls, of who was active, and of cards.
    pub calls_since: Option<Timestamp>,
    pub active_since: Option<Timestamp>,
    pub work_since: Option<Timestamp>,
    /// Workspaces with a past that is still being counted.
    pub to_count: i64,
    pub attention: Vec<Attention>,
    pub active: Vec<Active>,
    pub by_day: Vec<Day>,
    pub steps: Steps,
    /// Bytes now and as the period began, of texts with all their versions, and of files.
    pub texts: Number,
    pub files: Number,
    pub operations: Vec<OperationRow>,
    pub refusals: Vec<Refused>,
    pub unused: Vec<Unused>,
    pub clients: Vec<ClientRow>,
    pub server_version: &'static str,
    pub old_command_lines: Vec<Old>,
    pub work: Vec<WorkRow>,
}

impl Report {
    /// What takes longest, however seldom it is used: by what 95 of 100 calls took less than, then by half.
    pub fn slowest(&self) -> Vec<&OperationRow> {
        const MOST: usize = 10;
        let mut rows: Vec<&OperationRow> = self.operations.iter().collect();
        let time = |under: Option<u64>| under.unwrap_or(u64::MAX);
        rows.sort_by_key(|row| {
            let times = (time(row.most_under), time(row.half_under), row.calls.now);
            std::cmp::Reverse(times)
        });
        rows.truncate(MOST);
        rows
    }
}

struct Period {
    /// Hours: the first of the period before, the first and the last of this one.
    before: i64,
    start: i64,
    now: i64,
    days: i64,
}

impl Period {
    fn today(&self) -> i64 {
        self.now.div_euclid(24)
    }
    /// The first of the days, which are whole: today is one.
    fn first_day(&self) -> i64 {
        self.today() - self.days + 1
    }
    /// A number with the one before, if counting had begun by then.
    fn number(now: i64, before: i64, comparable: bool) -> Number {
        Number {
            now,
            before: comparable.then_some(before),
        }
    }
}

fn hour_at(hour: i64) -> Timestamp {
    Timestamp(hour * 3_600_000)
}

fn day_at(day: i64) -> Timestamp {
    hour_at(day * 24)
}

/// What the instance's admins see of the last `days`. `max_files` is the most bytes of a workspace's files.
pub fn report(app: &App, actor: &Actor, days: i64, max_files: u64) -> Result<Report> {
    if !(1..=DAYS_KEPT / 2).contains(&days) {
        let most = DAYS_KEPT / 2;
        return Err(Error::invalid("days", format!("must be from 1 to {most}")));
    }
    let now = hour_now();
    let period = Period {
        before: now - 2 * days * 24 + 1,
        start: now - days * 24 + 1,
        now,
        days,
    };
    app.platform_read(|connection| require_instance_admin(connection, actor))?;
    // Out of the workspaces' files, so before the rest is read.
    let to_count = far_behind(app)?;
    let closed = upkeep::closed(app)?.into_iter();
    let closed = closed.map(|workspace| Attention::Closed { workspace });
    let mut report = app.platform_read(|connection| {
        build(
            connection,
            &period,
            app.counting().is_on(),
            max_files,
            to_count,
        )
    })?;
    report.attention.splice(0..0, closed);
    Ok(report)
}

fn build(
    c: &Connection,
    period: &Period,
    counting: bool,
    max_files: u64,
    to_count: i64,
) -> Result<Report> {
    let one = |sql: &str| -> Result<Option<i64>> { Ok(c.query_row(sql, [], |row| row.get(0))?) };
    let calls_since = one("SELECT min(hour) FROM overview_times")?;
    let active_since = one("SELECT min(day) FROM overview_days WHERE name = 'active_agents'")?;
    let work_since = one("SELECT min(day) FROM overview_work")?;
    let comparable = calls_since.is_some_and(|since| since <= period.before);
    let operations = operations(c, period, comparable)?;
    let refusals = refusals(c, period, comparable)?;
    let mut attention = failing(&refusals);
    attention.extend(refusing(&operations, &refusals));
    attention.extend(looping(c, period)?);
    attention.extend(near_limits(c, period, max_files)?);

    let used: HashSet<(&str, &str)> = operations
        .iter()
        .filter(|row| row.calls.now > 0)
        .map(|row| (row.surface.as_str(), row.operation.as_str()))
        .collect();
    let all: Vec<Operation> = [Surface::Mcp, Surface::Cli]
        .into_iter()
        .flat_map(Operation::all)
        .collect();
    // A tool with actions is there by itself too, for calls without a valid one.
    let has_actions: HashSet<&str> = all
        .iter()
        .filter_map(|operation| Some(operation.name.split_once(':')?.0))
        .collect();
    let unused = all
        .iter()
        .filter(|operation| !has_actions.contains(operation.name))
        .filter(|operation| !used.contains(&(surface_name(operation.surface), operation.name)))
        .map(|operation| Unused {
            surface: operation.surface,
            operation: operation.name,
        })
        .collect();
    Ok(Report {
        days: period.days,
        from: hour_at(period.start),
        to: Timestamp::now(),
        counting,
        calls_since: calls_since.map(hour_at),
        active_since: active_since.map(day_at),
        work_since: work_since.map(day_at),
        to_count,
        attention,
        active: active(c, period, active_since)?,
        by_day: by_day(c, period)?,
        steps: steps(c, period)?,
        texts: growth(c, period, "bytes_texts")?,
        files: growth(c, period, "bytes_files")?,
        unused,
        clients: clients(c, period)?,
        server_version: env!("CARGO_PKG_VERSION"),
        old_command_lines: old_command_lines(c, period)?,
        work: work(c, period, work_since)?,
        refusals: refusals
            .into_iter()
            .filter(|row| row.calls.now > 0)
            .take(LISTED as usize)
            .collect(),
        operations: operations
            .into_iter()
            .filter(|row| row.calls.now > 0)
            .collect(),
    })
}

// ---- Tools and commands ----

/// The least that this part of the calls took less than, of those told apart.
fn under(times: &Times, percent: i64) -> Option<u64> {
    let all: i64 = times.iter().sum();
    let mut so_far = 0;
    for (count, under) in times.iter().zip(UNDER) {
        so_far += count;
        if so_far * 100 >= all * percent {
            return Some(under);
        }
    }
    None
}

fn operations(c: &Connection, period: &Period, comparable: bool) -> Result<Vec<OperationRow>> {
    let sums = sums_of_times();
    let times: HashMap<(String, String), Times> = query_all(
        c,
        &format!(
            "SELECT surface, operation, {sums} FROM overview_times WHERE hour >= ?1 GROUP BY 1, 2"
        ),
        [period.start],
        |row| Ok(((row.get(0)?, row.get(1)?), times_from(row, 2)?)),
    )?
    .into_iter()
    .collect();
    let mut rows = query_all(
        c,
        "SELECT surface, operation,
                sum(iif(hour >= ?1, calls, 0)), sum(iif(hour < ?1, calls, 0)),
                sum(iif(hour >= ?1 AND outcome = 'refused', calls, 0)),
                sum(iif(hour < ?1 AND outcome = 'refused', calls, 0)),
                sum(iif(hour >= ?1 AND outcome = 'failed', calls, 0)),
                sum(iif(hour < ?1 AND outcome = 'failed', calls, 0)),
                sum(iif(hour >= ?1, bytes, 0)), max(iif(hour >= ?1, largest, 0))
         FROM overview_calls WHERE hour >= ?2 GROUP BY 1, 2",
        [period.start, period.before],
        |row| {
            let number = |at: usize| -> rusqlite::Result<Number> {
                Ok(Period::number(row.get(at)?, row.get(at + 1)?, comparable))
            };
            let (surface, operation): (String, String) = (row.get(0)?, row.get(1)?);
            let calls = number(2)?;
            let mcp = surface == "mcp" && calls.now > 0;
            let bytes: i64 = row.get(8)?;
            let largest: i64 = row.get(9)?;
            let times = times.get(&(surface.clone(), operation.clone()));
            Ok(OperationRow {
                calls,
                refused: number(4)?,
                failed: number(6)?,
                half_under: times.and_then(|times| under(times, 50)),
                most_under: times.and_then(|times| under(times, 95)),
                answer: mcp.then(|| bytes / calls.now),
                largest: mcp.then_some(largest),
                surface,
                operation,
            })
        },
    )?;
    rows.sort_by(|a, b| {
        (b.calls.now, &a.surface, &a.operation).cmp(&(a.calls.now, &b.surface, &b.operation))
    });
    Ok(rows)
}

/// Of what failed too, whose reasons say so.
fn refusals(c: &Connection, period: &Period, comparable: bool) -> Result<Vec<Refused>> {
    query_all(
        c,
        "SELECT o.surface, o.operation, o.reason,
                sum(iif(o.hour >= ?1, o.calls, 0)) AS now, sum(iif(o.hour < ?1, o.calls, 0)),
                (SELECT count(DISTINCT a.agent_id) FROM overview_agent_refusals a
                 WHERE a.hour >= ?1 AND a.surface = o.surface AND a.operation = o.operation
                   AND a.reason = o.reason)
         FROM overview_calls o WHERE o.hour >= ?2 AND o.outcome <> 'done'
         GROUP BY 1, 2, 3 ORDER BY now DESC, 1, 2, 3",
        [period.start, period.before],
        |row| {
            Ok(Refused {
                surface: row.get(0)?,
                operation: row.get(1)?,
                reason: row.get(2)?,
                calls: Period::number(row.get(3)?, row.get(4)?, comparable),
                agents: known(row.get(5)?),
            })
        },
    )
}

/// There were calls, so none means that nobody knows, not that it was no one.
fn known(agents: i64) -> Option<i64> {
    (agents > 0).then_some(agents)
}

fn is_ours(reason: &str) -> bool {
    matches!(
        reason,
        "internal" | "storage_unavailable" | "scanner_unavailable"
    )
}

fn failing(refusals: &[Refused]) -> Vec<Attention> {
    let grew = |row: &&Refused| {
        is_ours(&row.reason)
            && row.calls.now >= FAILURES
            && row.calls.now > 2 * row.calls.before.unwrap_or(0)
    };
    let found = refusals.iter().filter(grew).take(LISTED as usize);
    found
        .map(|row| Attention::Failing {
            surface: row.surface.clone(),
            operation: row.operation.clone(),
            reason: row.reason.clone(),
            calls: row.calls,
        })
        .collect()
}

fn refusing(operations: &[OperationRow], refusals: &[Refused]) -> Vec<Attention> {
    let calls: HashMap<(&str, &str), Number> = operations
        .iter()
        .map(|row| ((row.surface.as_str(), row.operation.as_str()), row.calls))
        .collect();
    let grew = |row: &&Refused| {
        let Some(all) = calls.get(&(row.surface.as_str(), row.operation.as_str())) else {
            return false;
        };
        let part = |some: i64, all: i64| some as f64 / all.max(1) as f64;
        let now = part(row.calls.now, all.now);
        // Without a past, a fourth of all the calls is a lot.
        let usual = match (row.calls.before, all.before) {
            (Some(some), Some(all)) if all >= REFUSALS => part(some, all),
            _ => 0.125,
        };
        !is_ours(&row.reason) && row.calls.now >= REFUSALS && now >= 0.1 && now >= 2.0 * usual
    };
    let found = refusals.iter().filter(grew).take(LISTED as usize);
    found
        .map(|row| Attention::Refusing {
            surface: row.surface.clone(),
            operation: row.operation.clone(),
            reason: row.reason.clone(),
            calls: row.calls,
        })
        .collect()
}

fn looping(c: &Connection, period: &Period) -> Result<Vec<Attention>> {
    query_all(
        c,
        "SELECT coalesce(w.slug || '/' || a.name, r.agent_id), r.surface, r.operation, r.reason,
                max(r.calls), r.hour
         FROM overview_agent_refusals r
         LEFT JOIN agents a ON a.id = r.agent_id LEFT JOIN workspaces w ON w.id = r.workspace_id
         WHERE r.hour >= ?1 AND r.calls >= ?2
         GROUP BY r.agent_id, r.surface, r.operation, r.reason ORDER BY 5 DESC, 1 LIMIT ?3",
        (period.start, LOOP, LISTED),
        |row| {
            Ok(Attention::Looping {
                agent: row.get(0)?,
                surface: row.get(1)?,
                operation: row.get(2)?,
                reason: row.get(3)?,
                calls: row.get(4)?,
                at: hour_at(row.get(5)?),
            })
        },
    )
}

fn near_limits(c: &Connection, period: &Period, max_files: u64) -> Result<Vec<Attention>> {
    let limit = i64::try_from(max_files).unwrap_or(i64::MAX);
    let mut found = query_all(
        c,
        "SELECT w.slug, s.files FROM usage_storage s JOIN workspaces w ON w.id = s.workspace_id
         WHERE s.hour = (SELECT max(hour) FROM usage_storage n WHERE n.workspace_id = s.workspace_id)
           AND ?1 > 0 AND s.files >= ?1 / 100.0 * ?2 ORDER BY s.files DESC LIMIT ?3",
        (limit, NEARLY_FULL, LISTED),
        |row| {
            let bytes: i64 = row.get(1)?;
            Ok(Attention::NearlyFull {
                workspace: row.get(0)?,
                percent: (bytes as f64 * 100.0 / limit as f64) as i64,
                bytes,
                limit,
            })
        },
    )?;
    found.extend(query_all(
        c,
        "SELECT w.slug, sum(u.limited) AS times FROM usage u JOIN workspaces w ON w.id = u.id
         WHERE u.kind = 'workspace' AND u.hour >= ?1 GROUP BY u.id HAVING times >= ?2
         ORDER BY times DESC LIMIT ?3",
        (period.start, LIMITED, LISTED),
        |row| {
            Ok(Attention::Limited {
                workspace: row.get(0)?,
                times: row.get(1)?,
            })
        },
    )?);
    Ok(found)
}

fn clients(c: &Connection, period: &Period) -> Result<Vec<ClientRow>> {
    query_all(
        c,
        "SELECT o.surface, o.client, o.version, sum(o.calls) AS calls,
                (SELECT count(*) FROM overview_agent_clients a
                 WHERE a.surface = o.surface AND a.client = o.client AND a.version = o.version
                   AND a.last_hour >= ?1)
         FROM overview_calls o WHERE o.hour >= ?1
         GROUP BY 1, 2, 3 ORDER BY calls DESC, 1, 2, 3 LIMIT ?2",
        (period.start, LISTED),
        |row| {
            Ok(ClientRow {
                surface: row.get(0)?,
                client: row.get(1)?,
                version: row.get(2)?,
                calls: row.get(3)?,
                agents: known(row.get(4)?),
            })
        },
    )
}

/// `1.10.0-rc.1` as (1, 10, 0). None if it is not a version.
fn version(text: &str) -> Option<(u64, u64, u64)> {
    let release = text.split(['-', '+']).next()?;
    let mut parts = release.split('.').map(|part| part.parse().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

fn old_command_lines(c: &Connection, period: &Period) -> Result<Vec<Old>> {
    let server = version(env!("CARGO_PKG_VERSION"));
    let mut newest: BTreeMap<String, Old> = BTreeMap::new();
    let used = query_all(
        c,
        "SELECT coalesce(w.slug || '/' || a.name, k.agent_id), k.version, k.last_hour
         FROM overview_agent_clients k
         LEFT JOIN agents a ON a.id = k.agent_id LEFT JOIN workspaces w ON w.id = k.workspace_id
         WHERE k.client = 'feedme-cli' AND k.last_hour >= ?1
         ORDER BY k.last_hour",
        [period.start],
        |row| {
            Ok(Old {
                agent: row.get(0)?,
                version: row.get(1)?,
                last: hour_at(row.get(2)?),
            })
        },
    )?;
    for old in used {
        // Of two in one hour, the newer: it was upgraded.
        match newest.get(&old.agent) {
            Some(there)
                if there.last == old.last && version(&there.version) > version(&old.version) => {}
            _ => drop(newest.insert(old.agent.clone(), old)),
        }
    }
    let mut old: Vec<Old> = newest
        .into_values()
        .filter(|used| version(&used.version) < server)
        .collect();
    old.sort_by_key(|used| std::cmp::Reverse(used.last));
    old.truncate(LISTED as usize);
    Ok(old)
}

// ---- The instance ----

type Daily = HashMap<(i64, String), i64>;

fn daily(c: &Connection, from: i64) -> Result<Daily> {
    let rows = query_all(
        c,
        "SELECT day, name, value FROM overview_days WHERE day >= ?1",
        [from],
        |row| Ok(((row.get(0)?, row.get(1)?), row.get(2)?)),
    )?;
    Ok(rows.into_iter().collect())
}

fn active(c: &Connection, period: &Period, since: Option<i64>) -> Result<Vec<Active>> {
    let (today, first) = (period.today(), period.first_day());
    let days = daily(c, today - 7)?;
    let value = |day: i64, name: String| days.get(&(day, name)).copied();
    ["workspaces", "users", "agents"]
        .into_iter()
        .map(|kind| {
            let new = c.query_row(
                &format!(
                    "SELECT coalesce(sum(created_at >= ?1), 0), coalesce(sum(created_at < ?1), 0) FROM {kind}
                     WHERE created_at >= ?2"
                ),
                (day_at(first), day_at(first - period.days)),
                |row| {
                    Ok(Number {
                        now: row.get(0)?,
                        before: Some(row.get(1)?),
                    })
                },
            )?;
            // A week that began before the counts did is no week.
            let whole = since.is_some_and(|since| since <= today - 13);
            let before = value(today - 7, format!("week_{kind}")).filter(|_| whole);
            Ok(Active {
                kind,
                today: value(today, format!("active_{kind}")).unwrap_or(0),
                week: Number {
                    now: value(today, format!("week_{kind}")).unwrap_or(0),
                    before,
                },
                new,
            })
        })
        .collect()
}

/// A week at least, or there is no line to see.
fn by_day(c: &Connection, period: &Period) -> Result<Vec<Day>> {
    let first = period.first_day().min(period.today() - 6);
    let days = daily(c, first)?;
    let calls: HashMap<i64, [i64; 3]> = query_all(
        c,
        "SELECT hour / 24, sum(calls), sum(iif(outcome = 'refused', calls, 0)),
                sum(iif(outcome = 'failed', calls, 0))
         FROM overview_calls WHERE hour >= ?1 GROUP BY 1",
        [first * 24],
        |row| Ok((row.get(0)?, [row.get(1)?, row.get(2)?, row.get(3)?])),
    )?
    .into_iter()
    .collect();
    Ok((first..=period.today())
        .map(|day| {
            let of = |kind: &str| *days.get(&(day, format!("active_{kind}"))).unwrap_or(&0);
            let [all, refused, failed] = calls.get(&day).copied().unwrap_or_default();
            Day {
                date: Some(day_at(day)),
                workspaces: of("workspaces"),
                users: of("users"),
                agents: of("agents"),
                calls: all,
                refused,
                failed,
            }
        })
        .collect())
}

fn steps(c: &Connection, period: &Period) -> Result<Steps> {
    let first = period.first_day();
    let sums: HashMap<String, Number> = query_all(
        c,
        "SELECT name, sum(iif(day >= ?1, value, 0)), sum(iif(day < ?1, value, 0)) FROM overview_days
         WHERE day >= ?2 AND name LIKE 'agents\\_%' ESCAPE '\\' GROUP BY 1",
        [first, first - period.days],
        |row| Ok((row.get(0)?, Period::number(row.get(1)?, row.get(2)?, true))),
    )?
    .into_iter()
    .collect();
    let sum = |name: &str| {
        let none = Period::number(0, 0, true);
        sums.get(name).copied().unwrap_or(none)
    };
    Ok(Steps {
        created: sum("agents_created"),
        connected: sum("agents_connected"),
        claimed: sum("agents_claimed"),
        completed: sum("agents_completed"),
    })
}

fn growth(c: &Connection, period: &Period, name: &str) -> Result<Number> {
    let at = |day: i64| -> Result<Option<i64>> {
        let found = query_all(
            c,
            "SELECT value FROM overview_days WHERE name = ?1 AND day <= ?2 ORDER BY day DESC LIMIT 1",
            (name, day),
            |row| row.get(0),
        )?;
        Ok(found.first().copied())
    };
    Ok(Number {
        now: at(period.today())?.unwrap_or(0),
        before: at(period.first_day() - 1)?,
    })
}

// ---- Work ----

fn work(c: &Connection, period: &Period, since: Option<i64>) -> Result<Vec<WorkRow>> {
    let first = period.first_day();
    let comparable = since.is_some();
    let counts = query_all(
        c,
        "SELECT coalesce(w.slug, o.workspace_id), o.what,
                sum(iif(o.day >= ?1, o.cards, 0)), sum(iif(o.day < ?1, o.cards, 0))
         FROM overview_work o LEFT JOIN workspaces w ON w.id = o.workspace_id
         WHERE o.day >= ?2 GROUP BY 1, 2",
        [first, first - period.days],
        |row| {
            let number = Period::number(row.get(2)?, row.get(3)?, comparable);
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, number))
        },
    )?;
    let mut workspaces: BTreeMap<String, HashMap<String, Number>> = BTreeMap::new();
    for (workspace, what, number) in counts {
        workspaces
            .entry(workspace)
            .or_default()
            .insert(what, number);
    }
    let mut rows: Vec<WorkRow> = workspaces
        .into_iter()
        .map(|(workspace, counts)| {
            let none = Period::number(0, 0, comparable);
            let of = |what: &str| counts.get(what).copied().unwrap_or(none);
            let longer = of(TOOK_LONGER).now;
            let all: i64 = longer + TOOK.iter().map(|(_, name)| of(name).now).sum::<i64>();
            let mut so_far = 0;
            let half = TOOK.iter().find(|(_, name)| {
                so_far += of(name).now;
                all > 0 && so_far * 2 >= all
            });
            WorkRow {
                created: of("created"),
                claimed: of("claimed"),
                completed: of("completed"),
                expired: of("expired"),
                done_from_a_claim: all,
                half_done_under: half.map(|(minutes, _)| *minutes),
                workspace,
            }
        })
        .filter(|row| {
            [row.created, row.claimed, row.completed, row.expired]
                .iter()
                .any(|n| n.now > 0)
        })
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.completed.now + row.created.now));
    rows.truncate(LISTED as usize);
    Ok(rows)
}

const _: () = assert!(
    AGENT_DAYS_KEPT == 30,
    "the texts of /admin/overview say 30 days"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiny_numbers_have_no_percent() {
        let of = |now, before| Number { now, before }.percent();
        assert_eq!(of(2, Some(1)), None);
        assert_eq!(of(30, None), None);
        assert_eq!(of(30, Some(20)), Some(50));
        assert_eq!(of(0, Some(40)), Some(-100));
    }

    #[test]
    fn a_part_of_the_calls_took_less_than() {
        let mut times = Times::default();
        assert_eq!(under(&times, 50), Some(1), "none at all");
        (times[2], times[5], times[12]) = (50, 45, 5);
        assert_eq!(under(&times, 50), Some(5));
        assert_eq!(under(&times, 95), Some(50));
        assert_eq!(under(&times, 99), None);
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(version("1.9.0") < version("1.10.0"));
        assert_eq!(version("1.2.0-rc.1"), Some((1, 2, 0)));
        assert_eq!(version("new"), None);
    }
}
