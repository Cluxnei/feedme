//! What the database is doing, for who runs the instance: each statement by its text, how the writer is
//! shared, and how many readers are in use. Counted here, in memory, for one process, and read by
//! `service::database`.
//!
//! The text is the one in the code, with `?1` where a value goes. Values never get here: they are what people
//! wrote. SQLite's own trace tells of each run, so that a statement is counted however it was run.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use rusqlite::ffi::{
    SQLITE_STMTSTATUS_FULLSCAN_STEP, SQLITE_STMTSTATUS_RUN, SQLITE_STMTSTATUS_SORT,
};
use serde::{Deserialize, Serialize};

use super::trace::{self, Event};
use crate::operation::{self, Operation};
use crate::time::Timestamp;

/// Memory bounds, of a file and of all of them. Our code has some three hundred statements, each about 1.5 KB
/// here, and there is a file for each workspace: what is past these is counted together.
const MAX_STATEMENTS: usize = 600;
const MAX_STATEMENTS_IN_ALL: usize = 4000;
const MAX_FILES: usize = 100;
/// Statements that a connection remembers. It keeps 64 prepared.
const MAX_KNOWN: usize = 200;
const OTHERS: &str = "all other statements";
const OTHER_FILES: &str = "all other files";

/// How many times something took less than this many microseconds. The last ones took longer than all.
pub const BOUNDS: [u64; 5] = [100, 1_000, 10_000, 100_000, 1_000_000];

/// How long the many times took that something was done.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Spread {
    pub count: u64,
    pub total_ns: u64,
    pub worst_ns: u64,
    /// By `BOUNDS`.
    pub times: [u64; BOUNDS.len() + 1],
    /// Who took the longest: the name of an `Operation`.
    pub worst_in: Option<String>,
}

impl Spread {
    /// Whether it was the longest so far.
    fn add(&mut self, took: Duration) -> bool {
        let ns = u64::try_from(took.as_nanos()).unwrap_or(u64::MAX);
        let slot = BOUNDS.iter().position(|bound| ns < bound * 1000);
        self.times[slot.unwrap_or(BOUNDS.len())] += 1;
        self.count += 1;
        self.total_ns = self.total_ns.saturating_add(ns);
        let worst = ns > self.worst_ns;
        self.worst_ns = self.worst_ns.max(ns);
        worst
    }

    pub fn mean_ns(&self) -> u64 {
        self.total_ns / self.count.max(1)
    }

    pub fn merge(&mut self, other: &Self) {
        if other.worst_ns > self.worst_ns {
            self.worst_ns = other.worst_ns;
            self.worst_in.clone_from(&other.worst_in);
        }
        self.count += other.count;
        self.total_ns += other.total_ns;
        for (slot, more) in self.times.iter_mut().zip(other.times) {
            *slot += more;
        }
    }
}

/// Runs and nanoseconds, of a while.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct While {
    pub count: u64,
    pub ns: u64,
    pub worst_ns: u64,
}

impl While {
    fn add(&mut self, other: Self) {
        self.count += other.count;
        self.ns += other.ns;
        self.worst_ns = self.worst_ns.max(other.worst_ns);
    }

    pub fn mean_ns(self) -> u64 {
        self.ns / self.count.max(1)
    }
}

/// The last ten to twenty minutes, apart from all that was before: what is slow now, and was not.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct Lately {
    now: While,
    last: While,
    pub before: While,
}

impl Lately {
    fn add(&mut self, took: Duration) {
        let ns = u64::try_from(took.as_nanos()).unwrap_or(u64::MAX);
        self.now.add(While {
            count: 1,
            ns,
            worst_ns: ns,
        });
    }

    fn turn(&mut self) {
        self.before.add(self.last);
        self.last = std::mem::take(&mut self.now);
    }

    pub fn recent(self) -> While {
        let mut recent = self.last;
        recent.add(self.now);
        recent
    }

    pub fn merge(&mut self, other: &Self) {
        self.now.add(other.now);
        self.last.add(other.last);
        self.before.add(other.before);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Statement {
    /// On one line.
    pub sql: String,
    pub time: Spread,
    pub lately: Lately,
    /// That it answered with, in all.
    pub rows: u64,
    /// That it read by going through a whole table or index, each time it ran.
    pub scanned: u64,
    /// Whether SQLite sorted for it, for want of an index in that order.
    pub sorts: bool,
    /// The minute in which the log last told of it, and how often it was slow since, untold.
    #[serde(skip)]
    told: Option<u64>,
    #[serde(skip)]
    untold: u64,
}

impl Statement {
    pub fn new(sql: &str) -> Self {
        Self {
            sql: one_line(sql),
            time: Spread::default(),
            lately: Lately::default(),
            rows: 0,
            scanned: 0,
            sorts: false,
            told: None,
            untold: 0,
        }
    }

    pub fn merge(&mut self, other: &Self) {
        self.time.merge(&other.time);
        self.lately.merge(&other.lately);
        self.rows += other.rows;
        self.scanned = self.scanned.max(other.scanned);
        self.sorts |= other.sorts;
    }
}

/// Without the comments and the indentation of the code.
fn one_line(sql: &str) -> String {
    let lines = sql
        .lines()
        .map(|line| line.split("--").next().unwrap_or_default());
    let words: Vec<&str> = lines.flat_map(str::split_whitespace).collect();
    words.join(" ")
}

/// Each with a lock of its own, which only those that run the same one at the same moment wait for.
type Shared = Arc<Mutex<Statement>>;

/// How the one writer is shared.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Writer {
    /// From wanting it to having it.
    pub waited: Spread,
    pub waited_lately: Lately,
    /// From having it to the end of the transaction.
    pub held: Spread,
}

/// A statement that has begun and not ended.
struct Running {
    id: usize,
    counted: Shared,
    /// This one included, since it was prepared.
    runs: u64,
    began: Instant,
    rows: u64,
}

/// What a statement goes through to answer, on average.
struct Effort {
    scanned: u64,
    sorts: bool,
}

/// Of the ids of statements, which nobody outside chooses: the standard hash guards against that, and costs more than
/// all else that is done for a statement.
#[derive(Default)]
struct ById(u64);

impl Hasher for ById {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        bytes
            .iter()
            .for_each(|byte| self.write_usize(usize::from(*byte)));
    }

    fn write_usize(&mut self, id: usize) {
        // They are addresses, whose last bits are all the same: the table goes by the first and the last ones.
        let mixed = (self.0 ^ id as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 = mixed ^ (mixed >> 32);
    }
}

struct Slow {
    what: String,
    took: Duration,
    operation: Option<Operation>,
    more: u64,
}

/// The numbers of one database file. They outlive the connections to it.
pub struct Watch {
    pub file: String,
    slow: Option<Duration>,
    statements: Mutex<HashMap<Box<str>, Shared>>,
    minute: AtomicU64,
    /// Those of every file.
    in_all: Arc<AtomicUsize>,
    writer: Mutex<Writer>,
    reading: AtomicUsize,
    most_reading: AtomicUsize,
    /// What the log is to be told once no connection waits for that.
    to_tell: Mutex<Vec<Slow>>,
    something_to_tell: AtomicBool,
}

/// What was counted of a file, to be added up and shown.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Counted {
    pub file: String,
    pub statements: Vec<Statement>,
    pub writer: Writer,
    pub reading: usize,
    pub most_reading: usize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Watch {
    fn new(file: &str, slow: Option<Duration>, in_all: Arc<AtomicUsize>) -> Self {
        Self {
            file: file.to_owned(),
            slow,
            statements: Mutex::default(),
            minute: AtomicU64::new(0),
            in_all,
            writer: Mutex::default(),
            reading: AtomicUsize::new(0),
            most_reading: AtomicUsize::new(0),
            to_tell: Mutex::default(),
            something_to_tell: AtomicBool::new(false),
        }
    }

    /// Counts all that is run on this connection from now on. It is called for each row that anybody reads, so what
    /// it does then has to take a few nanoseconds.
    pub fn attach(self: &Arc<Self>, connection: &Connection) -> rusqlite::Result<()> {
        let watch = Arc::clone(self);
        // More than one runs when one is asked while the rows of another are read, and when a search reads its own
        // tables.
        let mut running: Vec<Running> = Vec::new();
        // What each prepared statement is counted in, by its id. None: it is not.
        let mut known: HashMap<usize, Option<Shared>, BuildHasherDefault<ById>> =
            HashMap::default();
        // While one of ours runs others of SQLite's own, those that begin are of no interest until it ends.
        let mut in_search = false;
        trace::trace(connection, move |event, statement| {
            let id = statement.id();
            let at = running.iter().rposition(|other| other.id == id);
            match (event, at) {
                (Event::Began, None) => {
                    // One that never ran is a new one, which may have the id of one that is gone. Its text is read
                    // then only: it is long, and nobody else needs it in the processor's cache.
                    let runs = statement.status(SQLITE_STMTSTATUS_RUN);
                    let is_new = runs == 0;
                    let counted = known.get(&id).filter(|_| !is_new).cloned();
                    let counted = counted.unwrap_or_else(|| {
                        if known.len() >= MAX_KNOWN {
                            known.clear();
                        }
                        let text = str::from_utf8(statement.text()).unwrap_or(OTHERS);
                        let counted = watch.counted_in(text);
                        known.insert(id, counted.clone());
                        counted
                    });
                    if let Some(counted) = counted {
                        running.push(Running {
                            id,
                            counted,
                            runs: runs + 1,
                            began: Instant::now(),
                            rows: 0,
                        });
                    } else {
                        in_search = !running.is_empty();
                    }
                }
                (Event::Row, Some(at)) => running[at].rows += 1,
                (Event::Ended, Some(at)) => {
                    let ran = running.swap_remove(at);
                    let took = ran.began.elapsed();
                    // SQLite adds these up over the runs, so not each has to ask: the first ones, and then some.
                    let effort = (ran.runs < 4 || ran.runs.is_multiple_of(16)).then(|| Effort {
                        scanned: statement.status(SQLITE_STMTSTATUS_FULLSCAN_STEP) / ran.runs,
                        sorts: statement.status(SQLITE_STMTSTATUS_SORT) > 0,
                    });
                    watch.ran(&ran.counted, took, ran.rows, effort);
                }
                _ => {}
            }
            in_search &= !running.is_empty();
            !in_search
        })
    }

    fn counted_in(&self, sql: &str) -> Option<Shared> {
        // What a search runs on its own tables, some thousand times: that is in its own time. Only SQLite writes the
        // name of the file like this, as in `PRAGMA 'main'.data_version`.
        if sql.contains("'main'.") {
            return None;
        }
        let mut statements = lock(&self.statements);
        if let Some(counted) = statements.get(sql) {
            return Some(Arc::clone(counted));
        }
        let full = statements.len() >= MAX_STATEMENTS
            || self.in_all.load(Relaxed) >= MAX_STATEMENTS_IN_ALL;
        let sql = if full { OTHERS } else { sql };
        let counted = statements.entry(sql.into()).or_insert_with(|| {
            self.in_all.fetch_add(1, Relaxed);
            Arc::new(Mutex::new(Statement::new(sql)))
        });
        Some(Arc::clone(counted))
    }

    fn ran(&self, counted: &Shared, took: Duration, rows: u64, effort: Option<Effort>) {
        let mut statement = lock(counted);
        if statement.time.add(took) {
            statement.time.worst_in = operation::current().map(|operation| operation.to_string());
        }
        statement.lately.add(took);
        statement.rows += rows;
        if let Some(effort) = effort {
            statement.scanned = effort.scanned;
            statement.sorts |= effort.sorts;
        }
        if self.slow.is_none_or(|limit| took < limit) {
            return;
        }
        // Once a minute: a statement that is slow is slow for everybody.
        let minute = self.minute.load(Relaxed);
        if statement.told == Some(minute) {
            statement.untold += 1;
            return;
        }
        statement.told = Some(minute);
        let slow = Slow {
            what: statement.sql.clone(),
            took,
            operation: operation::current(),
            more: std::mem::take(&mut statement.untold),
        };
        drop(statement);
        self.tell_later(slow);
    }

    fn tell_later(&self, slow: Slow) {
        lock(&self.to_tell).push(slow);
        self.something_to_tell.store(true, Relaxed);
    }

    /// Tells the log what was slow. After a transaction, so that nobody waits for the log.
    pub fn tell(&self) {
        if !self.something_to_tell.load(Relaxed) {
            return;
        }
        self.something_to_tell.store(false, Relaxed);
        for slow in std::mem::take(&mut *lock(&self.to_tell)) {
            let Slow {
                what,
                took,
                operation,
                more,
            } = slow;
            let ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
            let operation = operation.map_or("none", |operation| operation.name);
            tracing::warn!(
                ms,
                operation,
                file = self.file,
                more_since_last_told = more,
                "slow: {what}"
            );
        }
    }

    pub fn wrote(&self, waited: Duration, held: Duration) {
        let who = || operation::current().map(|operation| operation.to_string());
        let mut writer = lock(&self.writer);
        if writer.waited.add(waited) {
            writer.waited.worst_in = who();
        }
        writer.waited_lately.add(waited);
        if writer.held.add(held) {
            writer.held.worst_in = who();
        }
    }

    /// One more is reading, until what this returns is dropped.
    pub fn reads(&self) -> Reading<'_> {
        let now = self.reading.fetch_add(1, Relaxed) + 1;
        self.most_reading.fetch_max(now, Relaxed);
        Reading(self)
    }

    fn all(&self) -> Vec<Shared> {
        lock(&self.statements).values().cloned().collect()
    }

    pub fn counted(&self) -> Counted {
        Counted {
            file: self.file.clone(),
            statements: self.all().iter().map(|each| lock(each).clone()).collect(),
            writer: lock(&self.writer).clone(),
            reading: self.reading.load(Relaxed),
            most_reading: self.most_reading.load(Relaxed),
        }
    }
}

pub struct Reading<'w>(&'w Watch);

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        self.0.reading.fetch_sub(1, Relaxed);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub on: bool,
    /// What takes this long is told to the log. None: nothing is.
    pub slow: Option<Duration>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            on: true,
            slow: Some(Duration::from_millis(200)),
        }
    }
}

/// The numbers of every file that was open since the start, whether it is now or not.
pub struct Watches {
    settings: Settings,
    pub since: Timestamp,
    files: Mutex<HashMap<String, Arc<Watch>>>,
    statements: Arc<AtomicUsize>,
}

impl Watches {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            since: Timestamp::now(),
            files: Mutex::default(),
            statements: Arc::default(),
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// The numbers of a file, the same ones each time that it is opened. None: nothing is counted.
    pub fn file(&self, name: &str) -> Option<Arc<Watch>> {
        if !self.settings.on {
            return None;
        }
        let mut files = lock(&self.files);
        let full = files.len() >= MAX_FILES && !files.contains_key(name);
        let name = if full { OTHER_FILES } else { name };
        let watch = files.entry(name.to_owned()).or_insert_with(|| {
            let in_all = Arc::clone(&self.statements);
            Arc::new(Watch::new(name, self.settings.slow, in_all))
        });
        Some(Arc::clone(watch))
    }

    /// Lets go of the numbers of a file that is gone.
    pub fn forget(&self, name: &str) {
        let gone = lock(&self.files).remove(name);
        if let Some(gone) = gone {
            self.statements
                .fetch_sub(lock(&gone.statements).len(), Relaxed);
        }
    }

    fn all(&self) -> Vec<Arc<Watch>> {
        lock(&self.files).values().cloned().collect()
    }

    pub fn counted(&self) -> Vec<Counted> {
        self.all().iter().map(|watch| watch.counted()).collect()
    }

    /// The server calls it once a minute. Every tenth, what is recent becomes what was before.
    pub fn a_minute_later(&self) {
        for watch in self.all() {
            let minute = watch.minute.fetch_add(1, Relaxed) + 1;
            if !minute.is_multiple_of(10) {
                continue;
            }
            for statement in watch.all() {
                lock(&statement).lately.turn();
            }
            lock(&watch.writer).waited_lately.turn();
        }
    }
}

/// Times something, only if it is counted.
pub fn timer(watch: Option<&Arc<Watch>>) -> Option<Instant> {
    watch.map(|_| Instant::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOOK: Duration = Duration::from_micros(50);

    #[test]
    fn memory_is_bounded_however_many_files_and_statements_there_are() {
        let watches = Watches::new(Settings::default());
        for file in 0..MAX_FILES + 5 {
            let watch = watches.file(&format!("file {file}")).unwrap();
            for statement in 0..MAX_STATEMENTS + 5 {
                let counted = watch.counted_in(&format!("SELECT {statement}")).unwrap();
                watch.ran(&counted, TOOK, 1, None);
            }
        }
        let counted = watches.counted();
        assert_eq!(counted.len(), MAX_FILES + 1);
        let of = |file: &Counted| file.statements.len();
        let most = counted.iter().map(of).max().unwrap();
        assert_eq!(most, MAX_STATEMENTS + 1, "and the one for all others");
        let kept: usize = counted.iter().map(of).sum();
        assert!(kept <= MAX_STATEMENTS_IN_ALL + MAX_FILES + 1, "{kept}");
        // Nothing is lost: what has no place of its own is counted with the others.
        let runs = counted.iter().flat_map(|file| &file.statements);
        let runs: u64 = runs.map(|statement| statement.time.count).sum();
        assert_eq!(runs as usize, (MAX_FILES + 5) * (MAX_STATEMENTS + 5));
    }

    #[test]
    fn a_statement_is_not_taken_for_one_that_is_gone() {
        let watches = Watches::new(Settings::default());
        let watch = watches.file("database").unwrap();
        {
            let connection = Connection::open_in_memory().unwrap();
            watch.attach(&connection).unwrap();
            // Each is gone before the next, which often gets its place in memory.
            for round in 0..50 {
                for sql in ["SELECT 11", "SELECT 22", "SELECT 33 UNION SELECT 44"] {
                    let mut statement = connection.prepare(sql).unwrap();
                    let rows = statement.query_map([], |_| Ok(())).unwrap().count();
                    assert_eq!(rows, if sql.contains("44") { 2 } else { 1 }, "{round}");
                }
            }
        }
        let mut counted: Vec<_> = watch.counted().statements;
        counted.sort_by(|a, b| a.sql.cmp(&b.sql));
        let counts: Vec<_> = counted.iter().map(|s| (s.time.count, s.rows)).collect();
        assert_eq!(counts, [(50, 50), (50, 50), (50, 100)]);
        assert_eq!(Arc::strong_count(&watch), 2, "a closed connection lets go");
    }

    #[test]
    fn a_slow_statement_is_told_once_a_minute_with_how_many_more() {
        let settings = Settings {
            slow: Some(Duration::from_millis(1)),
            ..Settings::default()
        };
        let watches = Watches::new(settings);
        let watch = watches.file("database").unwrap();
        let counted = watch.counted_in("SELECT 1").unwrap();
        let slow = || watch.ran(&counted, Duration::from_millis(2), 1, None);
        let told = || {
            let told = std::mem::take(&mut *lock(&watch.to_tell));
            told.iter().map(|slow| slow.more).collect::<Vec<_>>()
        };
        watch.ran(&counted, TOOK, 1, None);
        assert_eq!(told(), [0; 0]);
        (0..3).for_each(|_| slow());
        assert_eq!(told(), [0]);
        watches.a_minute_later();
        slow();
        assert_eq!(told(), [2]);
    }
}
