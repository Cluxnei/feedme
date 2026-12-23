//! What the database is doing, for the instance's admins: what is wrong first, then the numbers that say so.
//! `db::watch` counts them. Here they are added up, set beside what the file itself tells, and kept for
//! `feedme admin database`, which is another process than the server.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::access::{Actor, require_instance_admin};
use super::query_all;
use crate::db::watch::{Counted, Lately, Spread, Statement, Writer};
use crate::time::Timestamp;
use crate::{App, Error, Result, os};

const MB: u64 = 1024 * 1024;
/// SQLite starts its log over at 4 MB. One this large was never let: something reads for very long.
const LOG_LARGE: u64 = 64 * MB;
/// Free pages are used again. Only so many are worth giving back to the disk.
const FREE_LARGE: u64 = 100 * MB;
const DISK_LOW: u64 = 500 * MB;
const DAYS_TO_ACT: i64 = 30;
/// How far back the growth is looked at, and how much of it there has to be to go by.
const GROWTH_DAYS: i64 = 30;
const GROWTH_KNOWN: i64 = 3;
/// A statement became slow if it takes this many times what it did, at least so long, and was seen so often.
const TIMES_SLOWER: u64 = 5;
const SLOWER_FLOOR_NS: u64 = 20_000_000;
const SEEN_LATELY: u64 = 5;
const SEEN_BEFORE: u64 = 50;
const WAITED_LONG_NS: u64 = 1_000_000_000;
/// The largest tables and indexes that are told of, of each file, and the statements in all.
const LARGEST: usize = 12;
const STATEMENTS: usize = 60;
const FILES: usize = 10;
/// Sizing the tables reads the whole file. The server does it once a day, up to this size.
const SIZED_UP_TO: u64 = 2 * 1024 * MB;

/// What a file tells of itself.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Facts {
    pub bytes: u64,
    pub free_bytes: u64,
    pub log_bytes: u64,
    /// How often the log was started over since the file was made, after all in it went to the file.
    pub log_restarts: Option<u32>,
    /// What is in the log and not in the file yet.
    pub log_waiting_bytes: Option<u64>,
    /// Of the disk that it is on.
    pub disk_free: Option<u64>,
    pub a_day: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Table {
    pub name: String,
    /// The table that an index is of.
    pub index_of: Option<String>,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub facts: Facts,
    pub writer: Writer,
    pub reading: usize,
    pub most_reading: usize,
    pub statements_ns: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "what")]
pub enum Warning {
    DiskFull {
        file: String,
        days: i64,
        free: u64,
    },
    DiskLow {
        file: String,
        free: u64,
    },
    LogLarge {
        file: String,
        bytes: u64,
    },
    BecameSlow {
        sql: String,
        ns: u64,
        before_ns: u64,
    },
    WritersWait {
        file: String,
        worst_ns: u64,
    },
    FreePages {
        file: String,
        bytes: u64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    /// Milliseconds since 1970, as is `since`: when the server that counted this started.
    pub taken_at: i64,
    pub since: i64,
    /// None if nothing is counted.
    pub slow_ms: Option<u64>,
    pub counting: bool,
    pub warnings: Vec<Warning>,
    /// The worst ones, and all the others in one if there are more.
    pub files: Vec<File>,
    pub file_count: usize,
    /// By the time that they took in all, the most first.
    pub statements: Vec<Statement>,
    pub statement_count: usize,
    pub tables: Vec<Table>,
    pub tables_at: Option<i64>,
}

impl Report {
    /// Of a server that has done nothing.
    pub fn empty() -> Self {
        let now = Timestamp::now().0;
        Self {
            taken_at: now,
            since: now,
            slow_ms: None,
            counting: true,
            warnings: Vec::new(),
            files: Vec::new(),
            file_count: 0,
            statements: Vec::new(),
            statement_count: 0,
            tables: Vec::new(),
            tables_at: None,
        }
    }

    pub fn seconds_old(&self) -> i64 {
        (Timestamp::now().0 - self.taken_at) / 1000
    }
}

/// How the database is now, from the server that counts.
pub fn report(app: &App, actor: &Actor) -> Result<Report> {
    app.read(|connection| require_instance_admin(connection, actor))?;
    take(app)
}

/// The same for another process: the sizes as they are now, and the counts that the server last kept. Without
/// any, nothing is counted in it. `sizing` sizes the tables again, which reads the whole file.
pub fn kept(app: &App, actor: &Actor, sizing: bool) -> Result<Report> {
    let now = report(app, actor)?;
    let kept = app.read(last)?;
    let mut report = match kept {
        None => now,
        Some(mut report) => {
            for file in &mut report.files {
                if let Some(same) = now.files.iter().find(|other| other.name == file.name) {
                    file.facts = same.facts.clone();
                }
            }
            // What became slow is known of every statement, and only the first ones are kept.
            let slower = report.warnings.into_iter();
            let slower = slower.filter(|it| matches!(it, Warning::BecameSlow { .. }));
            report.warnings = warnings(&report.files, slower.collect());
            report
        }
    };
    if sizing {
        report.tables = app.read(tables)?;
        report.tables_at = Some(Timestamp::now().0);
    }
    Ok(report)
}

fn last(connection: &Connection) -> Result<Option<Report>> {
    let sql = "SELECT report FROM database_status WHERE id = 1";
    let report: Option<String> = connection.query_row(sql, [], |row| row.get(0)).optional()?;
    // One of another version is as good as none: the next is a minute away.
    Ok(report.and_then(|report| serde_json::from_str(&report).ok()))
}

fn take(app: &App) -> Result<Report> {
    let settings = app.watches().settings();
    let path = &app.config().database;
    let (facts, tables) = app.read(|connection| {
        let before = last(connection)?;
        let tables = before.map(|report| (report.tables, report.tables_at));
        Ok((facts(connection, path, FILE)?, tables.unwrap_or_default()))
    })?;
    let counted = app.watches().counted();
    let mut statements = merged(&counted);
    let mut files: Vec<File> = counted
        .into_iter()
        .map(|counted| file(counted, &facts))
        .collect();
    if files.is_empty() {
        files.push(File {
            name: FILE.into(),
            facts: facts.clone(),
            writer: Writer::default(),
            reading: 0,
            most_reading: 0,
            statements_ns: 0,
        });
    }
    let warnings = warnings(&files, slower(&statements));
    statements.sort_by_key(|statement| std::cmp::Reverse(statement.time.total_ns));
    let (statement_count, file_count) = (statements.len(), files.len());
    statements.truncate(STATEMENTS);
    Ok(Report {
        taken_at: Timestamp::now().0,
        since: app.watches().since.0,
        slow_ms: settings.slow.map(|slow| slow.as_millis() as u64),
        counting: settings.on,
        warnings,
        files: worst(files),
        file_count,
        statements,
        statement_count,
        tables: tables.0,
        tables_at: tables.1,
    })
}

/// The name of the one file there is.
pub const FILE: &str = "database";

fn file(counted: Counted, facts: &Facts) -> File {
    let of = |statement: &Statement| statement.time.total_ns;
    File {
        name: counted.file,
        facts: facts.clone(),
        writer: counted.writer,
        reading: counted.reading,
        most_reading: counted.most_reading,
        statements_ns: counted.statements.iter().map(of).sum(),
    }
}

/// Each statement once, whichever files it ran on.
fn merged(counted: &[Counted]) -> Vec<Statement> {
    let mut all: HashMap<&str, Statement> = HashMap::new();
    for statement in counted.iter().flat_map(|file| &file.statements) {
        match all.get_mut(statement.sql.as_str()) {
            Some(known) => known.merge(statement),
            None => {
                all.insert(&statement.sql, statement.clone());
            }
        }
    }
    all.into_values().collect()
}

/// Those that took the most time, with the others added up as one.
fn worst(mut files: Vec<File>) -> Vec<File> {
    files.sort_by_key(|file| std::cmp::Reverse(file.statements_ns));
    if files.len() <= FILES {
        return files;
    }
    let others = files.split_off(FILES - 1);
    let mut rest = File {
        name: format!("{} others", others.len()),
        facts: Facts::default(),
        writer: Writer::default(),
        reading: 0,
        most_reading: 0,
        statements_ns: 0,
    };
    for file in others {
        rest.facts.bytes += file.facts.bytes;
        rest.facts.free_bytes += file.facts.free_bytes;
        rest.facts.log_bytes += file.facts.log_bytes;
        rest.writer.waited.merge(&file.writer.waited);
        rest.writer.waited_lately.merge(&file.writer.waited_lately);
        rest.writer.held.merge(&file.writer.held);
        rest.reading += file.reading;
        rest.most_reading = rest.most_reading.max(file.most_reading);
        rest.statements_ns += file.statements_ns;
    }
    files.push(rest);
    files
}

fn facts(connection: &Connection, path: &Path, name: &str) -> Result<Facts> {
    let number = |pragma: &str| -> Result<u64> {
        let value: i64 = connection.pragma_query_value(None, pragma, |row| row.get(0))?;
        Ok(value.unsigned_abs())
    };
    let page = number("page_size")?;
    let mut log = path.as_os_str().to_owned();
    log.push("-wal");
    let log = Path::new(&log);
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty());
    let bytes = number("page_count")? * page;
    Ok(Facts {
        bytes,
        free_bytes: number("freelist_count")? * page,
        log_bytes: std::fs::metadata(log).map_or(0, |log| log.len()),
        log_restarts: restarts(log),
        log_waiting_bytes: waiting(connection)?.map(|pages| pages * page),
        disk_free: os::free_space(folder.unwrap_or(Path::new("."))).ok(),
        a_day: growth(connection, name, bytes)?,
    })
}

/// The log's header counts its restarts: https://sqlite.org/fileformat2.html#walformat
fn restarts(log: &Path) -> Option<u32> {
    let mut header = [0; 16];
    std::fs::File::open(log)
        .ok()?
        .read_exact(&mut header)
        .ok()?;
    Some(u32::from_be_bytes(header[12..].try_into().ok()?))
}

/// How many pages of the log are not in the file yet. Asks, and does nothing about it.
fn waiting(connection: &Connection) -> Result<Option<u64>> {
    let counts = |row: &rusqlite::Row| Ok((row.get::<_, i64>(1)?, row.get::<_, i64>(2)?));
    let found = connection.query_row("PRAGMA wal_checkpoint(NOOP)", [], counts);
    Ok(found
        .ok()
        .and_then(|(all, done)| u64::try_from(all - done).ok()))
}

/// Bytes a day, over the days that are known. None: they are too few.
fn growth(connection: &Connection, file: &str, bytes: u64) -> Result<Option<i64>> {
    let today = today();
    let first: Option<(i64, i64)> = connection
        .query_row(
            "SELECT day, bytes FROM database_sizes WHERE file = ?1 AND day >= ?2 ORDER BY day LIMIT 1",
            (file, today - GROWTH_DAYS),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let known = first.filter(|(day, _)| today - day >= GROWTH_KNOWN);
    Ok(known.map(|(day, before)| (bytes as i64 - before) / (today - day)))
}

fn today() -> i64 {
    Timestamp::now().0 / (24 * 60 * 60 * 1000)
}

/// What somebody should do something about, the most urgent first. docs/operations.md says what.
fn warnings(files: &[File], slower: Vec<Warning>) -> Vec<Warning> {
    let mut found = Vec::new();
    for File { name, facts, .. } in files {
        let days = facts.disk_free.zip(facts.a_day.filter(|more| *more > 0));
        let days = days.map(|(free, more)| free as i64 / more);
        if let (Some(days @ ..=DAYS_TO_ACT), Some(free)) = (days, facts.disk_free) {
            let file = name.clone();
            found.push(Warning::DiskFull { file, days, free });
        } else if let Some(free @ ..DISK_LOW) = facts.disk_free {
            let file = name.clone();
            found.push(Warning::DiskLow { file, free });
        }
    }
    for File {
        name,
        facts,
        writer,
        ..
    } in files
    {
        if facts.log_bytes >= LOG_LARGE {
            let (file, bytes) = (name.clone(), facts.log_bytes);
            found.push(Warning::LogLarge { file, bytes });
        }
        let worst_ns = writer.waited_lately.recent().worst_ns;
        if worst_ns >= WAITED_LONG_NS {
            let file = name.clone();
            found.push(Warning::WritersWait { file, worst_ns });
        }
    }
    found.extend(slower);
    for File { name, facts, .. } in files {
        if facts.free_bytes >= FREE_LARGE && facts.free_bytes >= facts.bytes / 4 {
            let (file, bytes) = (name.clone(), facts.free_bytes);
            found.push(Warning::FreePages { file, bytes });
        }
    }
    found
}

/// Those that became slow, the one that takes the most time first.
fn slower(statements: &[Statement]) -> Vec<Warning> {
    let mut slower: Vec<_> = statements
        .iter()
        .filter(|statement| became_slow(&statement.lately))
        .collect();
    slower.sort_by_key(|statement| std::cmp::Reverse(statement.lately.recent().ns));
    let warning = |statement: &Statement| Warning::BecameSlow {
        sql: statement.sql.clone(),
        ns: statement.lately.recent().mean_ns(),
        before_ns: statement.lately.before.mean_ns(),
    };
    slower.into_iter().map(warning).collect()
}

fn became_slow(lately: &Lately) -> bool {
    let (recent, before) = (lately.recent(), lately.before);
    recent.count >= SEEN_LATELY
        && before.count >= SEEN_BEFORE
        && recent.mean_ns() >= SLOWER_FLOOR_NS.max(before.mean_ns() * TIMES_SLOWER)
}

/// Keeps the report for `kept`, and today's size. The server calls it every minute and as it stops. It acts
/// for nobody, which is why it takes no actor.
pub fn keep(app: &App) -> Result<()> {
    let report = take(app)?;
    let json = serde_json::to_string(&report).map_err(Error::internal)?;
    let today = today();
    app.write(|tx| {
        tx.execute(
            "INSERT INTO database_status (id, report) VALUES (1, ?1)
             ON CONFLICT DO UPDATE SET report = excluded.report",
            [&json],
        )?;
        for file in &report.files {
            tx.execute(
                "INSERT INTO database_sizes (file, day, bytes) VALUES (?1, ?2, ?3)
                 ON CONFLICT DO UPDATE SET bytes = excluded.bytes",
                (&file.name, today, file.facts.bytes as i64),
            )?;
        }
        tx.execute(
            "DELETE FROM database_sizes WHERE day < ?1",
            [today - 2 * GROWTH_DAYS],
        )?;
        Ok(())
    })
}

/// Sizes the tables and indexes, which reads the whole file: the server does it once a day.
pub fn size_tables(app: &App) -> Result<()> {
    let tables = app.read(|connection| {
        let pages: i64 = connection.pragma_query_value(None, "page_count", |row| row.get(0))?;
        let page: i64 = connection.pragma_query_value(None, "page_size", |row| row.get(0))?;
        if (pages * page).unsigned_abs() > SIZED_UP_TO {
            return Ok(None);
        }
        tables(connection).map(Some)
    })?;
    let Some(tables) = tables else {
        return Ok(());
    };
    let mut report = take(app)?;
    (report.tables, report.tables_at) = (tables, Some(Timestamp::now().0));
    let json = serde_json::to_string(&report).map_err(Error::internal)?;
    app.write(|tx| {
        let sql = "INSERT INTO database_status (id, report) VALUES (1, ?1)
                   ON CONFLICT DO UPDATE SET report = excluded.report";
        tx.execute(sql, [&json])?;
        Ok(())
    })
}

/// The largest, by the pages that they have. Reads the whole file.
fn tables(connection: &Connection) -> Result<Vec<Table>> {
    query_all(
        connection,
        "SELECT s.name, iif(m.type = 'index', m.tbl_name, NULL), sum(s.pgsize)
         FROM dbstat s LEFT JOIN sqlite_schema m ON m.name = s.name
         WHERE s.aggregate = 1 GROUP BY s.name ORDER BY 3 DESC, 1 LIMIT ?1",
        [LARGEST as i64],
        |row| {
            Ok(Table {
                name: row.get(0)?,
                index_of: row.get(1)?,
                bytes: row.get::<_, i64>(2)?.unsigned_abs(),
            })
        },
    )
}

/// How long nine in ten took at most, as far as the distribution tells: one of `watch::BOUNDS`, in microseconds.
pub fn nine_in_ten(spread: &Spread) -> Option<u64> {
    let mut left = spread.count.div_ceil(10);
    for (slot, times) in spread.times.iter().enumerate().rev() {
        if *times >= left {
            return crate::db::watch::BOUNDS.get(slot).copied();
        }
        left -= times;
    }
    None
}
