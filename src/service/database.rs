//! What the databases are doing, for the instance's admins: what is wrong first, then the numbers that say so.
//! `db::watch` counts them. Here they are added up, set beside what the files themselves tell, and kept for
//! `feedme admin database`, which is another process than the server.
//!
//! There may be a thousand files, so what is told of each every minute is read without opening it.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::access::{Actor, require_instance_admin};
use super::{query_all, upkeep};
use crate::db::watch::{Counted, Lately, Spread, Statement, Writer};
use crate::db::{PlatformTx, plain};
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
    #[serde(skip)]
    pub page_size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Table {
    pub name: String,
    /// The table that an index is of.
    pub index_of: Option<String>,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct File {
    /// Where it is, from the folder of the database.
    pub name: String,
    /// The workspace that it is of, by its slug.
    #[serde(default)]
    pub workspace: Option<String>,
    pub facts: Facts,
    pub writer: Writer,
    pub reading: usize,
    pub most_reading: usize,
    pub statements_ns: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "what")]
pub enum Warning {
    /// A workspace's, by its slug. The others go on.
    DoesNotOpen {
        file: String,
        workspace: String,
        why: String,
    },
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

/// How the databases are now, from the server that counts.
pub fn report(app: &App, actor: &Actor) -> Result<Report> {
    app.platform_read(|connection| require_instance_admin(connection, actor))?;
    take(app, look_at_all(app)?)
}

/// The same for another process: the sizes as they are now, and the counts that the server last kept. Without
/// any, nothing is counted in it. `sizing` sizes the tables again, which reads all files whole.
pub fn kept(app: &App, actor: &Actor, sizing: bool) -> Result<Report> {
    let mut now = report(app, actor)?;
    let mut report = match app.platform_read(last)? {
        None => now,
        Some(mut report) => {
            for file in &mut report.files {
                if let Some(same) = now.files.iter().find(|other| other.name == file.name) {
                    file.facts = same.facts.clone();
                }
            }
            // The sizes are of now, for all files. What is slow is known of all only to who counts.
            let counted = report.warnings.into_iter().filter(Warning::is_counted);
            now.warnings.retain(|it| !it.is_counted());
            now.warnings.extend(counted);
            report.warnings = now.warnings;
            report.warnings.sort_by_key(Warning::order);
            report
        }
    };
    if sizing {
        report.tables = tables(app, None)?.unwrap_or_default();
        report.tables_at = Some(Timestamp::now().0);
    }
    Ok(report)
}

impl Warning {
    /// Known from what the server counts, and not from the files.
    fn is_counted(&self) -> bool {
        matches!(self, Self::BecameSlow { .. } | Self::WritersWait { .. })
    }

    /// The most urgent first.
    fn order(&self) -> u8 {
        match self {
            Self::DoesNotOpen { .. } => 0,
            Self::DiskFull { .. } | Self::DiskLow { .. } => 1,
            Self::LogLarge { .. } | Self::WritersWait { .. } => 2,
            Self::BecameSlow { .. } => 3,
            Self::FreePages { .. } => 4,
        }
    }

    /// The file that it is about, if it is about one.
    pub fn file(&self) -> Option<&str> {
        match self {
            Self::DiskFull { .. } | Self::DiskLow { .. } | Self::BecameSlow { .. } => None,
            Self::DoesNotOpen { file, .. }
            | Self::LogLarge { file, .. }
            | Self::WritersWait { file, .. }
            | Self::FreePages { file, .. } => Some(file),
        }
    }
}

fn last(connection: &Connection) -> Result<Option<Report>> {
    let sql = "SELECT report FROM database_status WHERE id = 1";
    let report: Option<String> = connection.query_row(sql, [], |row| row.get(0)).optional()?;
    // One of another version is as good as none: the next is a minute away.
    Ok(report.and_then(|report| serde_json::from_str(&report).ok()))
}

/// Every file that there should be, with the id and the slug of its workspace.
fn all_files(app: &App) -> Result<Vec<(String, Option<[String; 2]>)>> {
    let sql = "SELECT id, slug FROM workspaces WHERE state = 'active' ORDER BY id";
    let workspaces = app.platform_read(|connection| {
        query_all(connection, sql, [], |row| {
            let id: String = row.get(0)?;
            Ok((name_of(&id), Some([id, row.get(1)?])))
        })
    })?;
    let platform = std::iter::once((FILE.to_owned(), None));
    Ok(platform.chain(workspaces).collect())
}

/// A file, the id and the address of its workspace, and how large a page of it is and how many are empty.
type Looked = (String, Option<[String; 2]>, Result<(u64, u64)>);

fn look_at_all(app: &App) -> Result<Vec<Looked>> {
    let looked = |(name, workspace): (String, Option<[String; 2]>)| {
        let pages = pages(app, &name, workspace.as_ref().map(|[id, _]| id.as_str()));
        (name, workspace, pages)
    };
    Ok(all_files(app)?.into_iter().map(looked).collect())
}

/// `look_at_all`, for what the server does by itself. Once it stops this opens no more files: it goes by what was last
/// seen of each, and gives None if there is one that it never saw.
fn look_unless_stopping(app: &App) -> Result<Option<Vec<Looked>>> {
    let mut all = Vec::new();
    for (name, workspace) in all_files(app)? {
        let id = workspace.as_ref().map(|[id, _]| id.as_str());
        let pages = match id {
            Some(id) if app.is_stopping() => match upkeep::last_seen(app, id) {
                Some(waits) => Ok((waits.page_size, waits.free_pages)),
                None => return Ok(None),
            },
            _ => pages(app, &name, id),
        };
        all.push((name, workspace, pages));
    }
    Ok(Some(all))
}

fn take(app: &App, all: Vec<Looked>) -> Result<Report> {
    let settings = app.watches().settings();
    let (tables, growth) = app.platform_read(|connection| {
        let before = last(connection)?;
        let tables = before.map(|report| (report.tables, report.tables_at));
        Ok((tables.unwrap_or_default(), first_sizes(connection)?))
    })?;
    let mut counted: HashMap<String, Counted> = HashMap::new();
    for one in app.watches().counted() {
        counted.insert(one.file.clone(), one);
    }
    let mut statements = merged(counted.values());
    let folder = app.home().folder();
    let disk_free = os::free_space(&folder).ok();
    let (mut files, mut found) = (Vec::new(), Vec::new());
    for (name, workspace, pages) in all {
        if let (Err(error), Some([_, slug])) = (&pages, &workspace)
            && let Some(why) = upkeep::why_closed(error)
        {
            found.push(Warning::DoesNotOpen {
                file: name.clone(),
                workspace: slug.clone(),
                why,
            });
        }
        // One that does not open still has its size.
        let pages = pages.unwrap_or_default();
        let mut facts = facts(&folder.join(&name), pages, growth.get(&name));
        facts.disk_free = disk_free;
        if name == FILE {
            facts.log_waiting_bytes = app.log_waiting().map(|pages| pages * facts.page_size);
        }
        let counted = counted.remove(&name);
        files.push(file(name, workspace.map(|[_, slug]| slug), facts, counted));
    }
    // Those that `watch` counts together, and any that is gone.
    for (name, one) in counted {
        files.push(file(name, None, Facts::default(), Some(one)));
    }
    found.extend(warnings(&files, slower(&statements)));
    statements.sort_by_key(|statement| std::cmp::Reverse(statement.time.total_ns));
    let (statement_count, file_count) = (statements.len(), files.len());
    statements.truncate(STATEMENTS);
    Ok(Report {
        taken_at: Timestamp::now().0,
        since: app.watches().since.0,
        slow_ms: settings.slow.map(|slow| slow.as_millis() as u64),
        counting: settings.on,
        warnings: found,
        files: worst(files),
        file_count,
        statements,
        statement_count,
        tables: tables.0,
        tables_at: tables.1,
    })
}

/// The name of the platform's file, here and in `watch`.
pub const FILE: &str = "platform.db";

/// That of a workspace's.
pub fn name_of(workspace_id: &str) -> String {
    format!("workspaces/{workspace_id}.db")
}

fn file(name: String, workspace: Option<String>, facts: Facts, counted: Option<Counted>) -> File {
    let mut file = File {
        name,
        workspace,
        facts,
        ..File::default()
    };
    if let Some(counted) = counted {
        file.writer = counted.writer;
        file.reading = counted.reading;
        file.most_reading = counted.most_reading;
        file.statements_ns = counted.statements.iter().map(|it| it.time.total_ns).sum();
    }
    file
}

/// Each statement once, whichever files it ran on.
fn merged<'c>(counted: impl Iterator<Item = &'c Counted>) -> Vec<Statement> {
    let mut all: HashMap<&str, Statement> = HashMap::new();
    for statement in counted.flat_map(|file| &file.statements) {
        match all.get_mut(statement.sql.as_str()) {
            Some(known) => known.merge(statement),
            None => {
                all.insert(&statement.sql, statement.clone());
            }
        }
    }
    all.into_values().collect()
}

/// The platform's, then those that took the most time, with the others added up as one.
fn worst(mut files: Vec<File>) -> Vec<File> {
    files.sort_by_key(|file| {
        let of_all = file.name == FILE;
        std::cmp::Reverse((of_all, file.statements_ns, file.facts.bytes))
    });
    if files.len() <= FILES {
        return files;
    }
    let others = files.split_off(FILES - 1);
    let mut rest = File {
        name: format!("{} others", others.len()),
        ..File::default()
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

/// How large a page of a file is, and how many are empty. Asked through SQLite, never of the file (`db::plain`).
fn pages(app: &App, name: &str, workspace: Option<&str>) -> Result<(u64, u64)> {
    if name == FILE {
        let sql = "SELECT page_size, freelist_count FROM pragma_page_size, pragma_freelist_count";
        return app.platform_read(|connection| {
            let number = |at| move |row: &rusqlite::Row| Ok(row.get::<_, i64>(at)?.unsigned_abs());
            Ok((
                connection.query_row(sql, [], number(0))?,
                connection.query_row(sql, [], number(1))?,
            ))
        });
    }
    let waits = upkeep::look(app, workspace.unwrap_or_default())?;
    Ok((waits.page_size, waits.free_pages))
}

fn facts(path: &Path, (page, free): (u64, u64), before: Option<&(i64, i64)>) -> Facts {
    let mut log = path.as_os_str().to_owned();
    log.push("-wal");
    let size = |path: &Path| std::fs::metadata(path).map_or(0, |about| about.len());
    let bytes = size(path);
    Facts {
        bytes,
        free_bytes: free * page,
        log_bytes: size(Path::new(&log)),
        // Its header counts them: https://sqlite.org/fileformat2.html#walformat
        log_restarts: plain::log_start::<16>(path)
            .map(|start| u32::from_be_bytes([start[12], start[13], start[14], start[15]])),
        log_waiting_bytes: None,
        disk_free: None,
        a_day: before.map(|(day, before)| (bytes as i64 - before) / (today() - day)),
        page_size: page,
    }
}

/// The first day that is known of each file, and its size then. Not of those that are known for too few days.
fn first_sizes(connection: &Connection) -> Result<HashMap<String, (i64, i64)>> {
    let today = today();
    // SQLite gives `bytes` of the row that has the least day.
    let sql = "SELECT file, min(day), bytes FROM database_sizes WHERE day >= ?1 GROUP BY file";
    let rows = query_all(connection, sql, [today - GROWTH_DAYS], |row| {
        Ok((row.get(0)?, (row.get(1)?, row.get(2)?)))
    })?;
    let known = rows
        .into_iter()
        .filter(|(_, (day, _)): &(_, (i64, i64))| today - day >= GROWTH_KNOWN);
    Ok(known.collect())
}

fn today() -> i64 {
    Timestamp::now().0 / (24 * 60 * 60 * 1000)
}

/// What somebody should do something about, the most urgent first. docs/operations.md says what.
fn warnings(files: &[File], slower: Vec<Warning>) -> Vec<Warning> {
    let mut found = Vec::new();
    // They share a disk, and fill it together. The one that grows the most is the first to look at.
    let grows = |file: &File| file.facts.a_day.unwrap_or(0);
    if let Some(most) = files.iter().max_by_key(|file| grows(file)) {
        let (file, free) = (most.name.clone(), most.facts.disk_free);
        let more: i64 = files.iter().map(grows).sum();
        let free = free.or_else(|| files.iter().find_map(|file| file.facts.disk_free));
        let days = free.filter(|_| more > 0).map(|free| free as i64 / more);
        match (days, free) {
            (Some(days @ ..=DAYS_TO_ACT), Some(free)) => {
                found.push(Warning::DiskFull { file, days, free });
            }
            (_, Some(free @ ..DISK_LOW)) => found.push(Warning::DiskLow { file, free }),
            _ => {}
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
/// for nobody, which is why it takes no actor. A server that stops before it saw every file leaves the last report as it is.
pub fn keep(app: &App) -> Result<()> {
    let Some(all) = look_unless_stopping(app)? else {
        return Ok(());
    };
    let report = take(app, all)?;
    let json = serde_json::to_string(&report).map_err(Error::internal)?;
    let today = today();
    let folder = app.home().folder();
    let names = all_files(app)?;
    let sizes = names.iter().filter_map(|(name, _)| {
        let about = std::fs::metadata(folder.join(name)).ok()?;
        Some((name, about.len() as i64))
    });
    let sizes: Vec<_> = sizes.collect();
    app.platform_write(|tx| {
        tx.execute(KEEP, [&json])?;
        let mut keep = tx.prepare_cached(
            "INSERT INTO database_sizes (file, day, bytes) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET bytes = excluded.bytes WHERE bytes <> excluded.bytes",
        )?;
        for (name, bytes) in &sizes {
            keep.execute((name, today, bytes))?;
        }
        tx.execute(
            "DELETE FROM database_sizes WHERE day < ?1",
            [today - 2 * GROWTH_DAYS],
        )?;
        Ok(())
    })
}

const KEEP: &str = "INSERT INTO database_status (id, report) VALUES (1, ?1)
    ON CONFLICT DO UPDATE SET report = excluded.report";

/// Deletes what is kept of a workspace's file. For whoever deletes one: call it in the same transaction.
pub fn forget(app: &App, tx: &PlatformTx, workspace_id: &str) -> Result<()> {
    let name = name_of(workspace_id);
    tx.execute("DELETE FROM database_sizes WHERE file = ?1", [&name])?;
    app.watches().forget(&name);
    Ok(())
}

/// Sizes the tables and indexes, which reads all files whole: the server does it once a day.
pub fn size_tables(app: &App) -> Result<()> {
    let Some(tables) = tables(app, Some(SIZED_UP_TO))? else {
        return Ok(());
    };
    let Some(all) = look_unless_stopping(app)? else {
        return Ok(());
    };
    let mut report = take(app, all)?;
    (report.tables, report.tables_at) = (tables, Some(Timestamp::now().0));
    let json = serde_json::to_string(&report).map_err(Error::internal)?;
    app.platform_write(|tx| {
        tx.execute(KEEP, [&json])?;
        Ok(())
    })
}

/// The largest, by the pages that they have, added up over all files. One file after the other, each read whole. None
/// if they are larger than `up_to`, all together, or if there is such a limit and the server stops meanwhile. One that
/// does not open is left out.
fn tables(app: &App, up_to: Option<u64>) -> Result<Option<Vec<Table>>> {
    let folder = app.home().folder();
    let sizes = all_files(app)?
        .into_iter()
        .map(|(name, _)| std::fs::metadata(folder.join(name)).map_or(0, |about| about.len()));
    if up_to.is_some_and(|most| sizes.sum::<u64>() > most) {
        return Ok(None);
    }
    let mut all: HashMap<(String, Option<String>), u64> = HashMap::new();
    let mut add = |tables: Vec<Table>| {
        for table in tables {
            *all.entry((table.name, table.index_of)).or_default() += table.bytes;
        }
    };
    add(app.platform_read(tables_of)?);
    for workspace in upkeep::active(app)? {
        // The day's sizes can wait for the next start. Whoever asked for them gets them.
        if up_to.is_some() && app.is_stopping() {
            return Ok(None);
        }
        match app.upkeep_read(&workspace, tables_of) {
            Ok(tables) => add(tables),
            Err(error) => tracing::debug!("workspace {workspace} is not sized: {error}"),
        }
    }
    let table = |((name, index_of), bytes)| Table {
        name,
        index_of,
        bytes,
    };
    let mut all: Vec<Table> = all.into_iter().map(table).collect();
    all.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    all.truncate(LARGEST);
    Ok(Some(all))
}

fn tables_of(connection: &Connection) -> Result<Vec<Table>> {
    query_all(
        connection,
        "SELECT s.name, iif(m.type = 'index', m.tbl_name, NULL), s.pgsize
         FROM dbstat s LEFT JOIN sqlite_schema m ON m.name = s.name
         WHERE s.aggregate = 1",
        [],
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
