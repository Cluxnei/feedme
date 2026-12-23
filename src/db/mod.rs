//! SQLite: `platform.db`, and a file for each workspace. Each has one writer and a few readers, in WAL.
//!
//! Everything here blocks. HTTP handlers go through `App::call`, which moves to a blocking thread.
//!
//! The order in which they are taken, so that nobody waits for each other: a workspace's writer first, and then,
//! while it is held, the platform to read. Whoever writes to the platform holds no workspace, and nobody holds two.
//! `Inside` checks it in debug builds, which the tests are.

mod migrate;
pub(crate) mod ours;
pub(crate) mod plain;
mod trace;
pub mod watch;
pub mod workspaces;

use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::limits::Limit;
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use crate::service::Actor;
use crate::service::tasks::Owed;
use crate::{Error, Result, os};
pub(crate) use migrate::VersionAtFault;
pub use migrate::{Schema, copy, copy_to, remove, sync};
use watch::Watch;

pub static PLATFORM: Schema = Schema {
    migrations: include!(concat!(env!("OUT_DIR"), "/migrations_platform.rs")),
};
pub static WORKSPACE: Schema = Schema {
    migrations: include!(concat!(env!("OUT_DIR"), "/migrations_workspace.rs")),
};

/// Of 1.x, for the databases that are converted (`split`).
pub static FIRST: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/migrations_1x.rs"));

/// Where everything is: the folder of the database of 1.x, whose path is still what is configured.
#[derive(Debug, Clone)]
pub struct Home {
    /// The database of 1.x, if there is one, or the text that took its name (`split`).
    pub first: PathBuf,
}

impl Home {
    pub fn new(first: &Path) -> Self {
        Self {
            first: first.to_owned(),
        }
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.first.with_file_name(name)
    }

    pub fn folder(&self) -> PathBuf {
        match self.first.parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder.to_owned(),
            _ => ".".into(),
        }
    }

    pub fn platform(&self) -> PathBuf {
        self.join("platform.db")
    }

    pub fn workspaces(&self) -> PathBuf {
        self.join("workspaces")
    }

    /// The files as they were before this version migrated them.
    pub fn undo(&self) -> PathBuf {
        self.join("undo").join(env!("CARGO_PKG_VERSION"))
    }

    /// Runs `f` while no other process is in here: for what makes files, and gives them their names.
    pub fn alone<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let _alone = plain::lock(&self.join(".lock")).map_err(Error::internal)?;
        f()
        // Closing the file lets go of it, also if the process is killed.
    }

    /// Where the file of a workspace is. Refuses an id that is none: it may come from a database that somebody else had.
    pub(crate) fn workspace(&self, id: &str) -> Result<PathBuf> {
        Ok(self.join(&name_of_workspace(id)?))
    }

    /// Whether there is any workspace's file.
    pub(crate) fn has_workspaces(&self) -> bool {
        let files = std::fs::read_dir(self.workspaces());
        files.is_ok_and(|files| {
            files
                .flatten()
                .any(|file| file.path().extension().is_some_and(|kind| kind == "db"))
        })
    }

    /// Whether there is an instance here, of 1.x too, or what is left of one, of which `App::open` says what is wrong.
    pub(crate) fn has_instance(&self) -> Result<bool> {
        Ok(self.platform().exists()
            || crate::split::is_database(&self.first)?
            || self.has_workspaces()
            || ours::is_ours(&self.join(RESTORING)))
    }

    /// Opens `platform.db`, bringing it to this version's schema. Made, if there is nothing here at all.
    pub fn open_platform(&self) -> Result<Db> {
        let path = self.platform();
        if !path.exists() {
            if self.has_workspaces() {
                return Err(Error::internal(anyhow::anyhow!(
                    "{} is missing, and there are workspaces beside it: put it back from a backup",
                    path.display()
                )));
            }
            if ours::is_ours(&self.join(RESTORING)) {
                return Err(Error::internal(anyhow::anyhow!(
                    "putting back a backup was cut short here: run `feedme admin restore` again to end it"
                )));
            }
            // A new instance would put its files in there.
            ours::check_place(&self.workspaces())?;
            ours::settle(&self.workspaces())?;
            drop(create(&path)?);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        os::private_sqlite_files().map_err(Error::internal)?;
        let mut connection = Connection::open_with_flags(&path, flags)?;
        configure(&connection)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        PLATFORM.apply(&mut connection, Some(&self.undo().join("platform.db")))?;
        Ok(Db::new(&path, PLATFORM_TUNING))
    }
}

/// The name of a workspace's file, in the folder of the instance and in a backup.
pub(crate) fn name_of_workspace(id: &str) -> Result<String> {
    if uuid::Uuid::try_parse(id).is_ok_and(|known| known.hyphenated().to_string() == id) {
        return Ok(format!("workspaces/{id}.db"));
    }
    Err(Error::internal(anyhow::anyhow!(
        "a workspace has an id that feedme gives to none: {id:?}"
    )))
}

/// The folder of a restore that has not ended (src/backup.rs).
pub(crate) const RESTORING: &str = "restore.tmp";

/// Everybody's, on every request: as many readers as there are requests, and a revocation is not lost to a power cut.
const PLATFORM_TUNING: Tuning = Tuning {
    readers: usize::MAX,
    idle: 8,
    patience: None,
    cache_kb: 2048,
    durable: true,
};

/// What a file is used with.
#[derive(Debug, Clone, Copy)]
pub struct Tuning {
    /// The most readers at once, and how many of them stay open.
    pub readers: usize,
    pub idle: usize,
    /// How long somebody waits for the writer or a reader. None: as long as it takes.
    pub patience: Option<Duration>,
    /// Of SQLite's own cache, for each connection.
    pub cache_kb: i64,
    /// Whether a commit is on the disk before it is answered, so that not even a power cut undoes it.
    pub durable: bool,
}

/// One database file.
pub struct Db {
    path: PathBuf,
    tuning: Tuning,
    pool: Mutex<Pool>,
    freed: Condvar,
    /// None: nothing is counted.
    watch: Option<Arc<Watch>>,
    _held: plain::Held,
}

#[derive(Default)]
struct Pool {
    /// None: it was not needed yet, or it is lent.
    writer: Option<Connection>,
    writing: bool,
    idle: Vec<Connection>,
    readers: usize,
}

/// A connection that goes back to its pool, a panic included: its transaction was rolled back by then.
struct Lent<'a> {
    db: &'a Db,
    connection: Option<Connection>,
    writer: bool,
}

/// A panic while holding the lock left nothing half done: what is under these is only taken and put back.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Db {
    pub fn new(path: &Path, tuning: Tuning) -> Self {
        Self {
            path: path.to_owned(),
            tuning,
            pool: Mutex::default(),
            freed: Condvar::new(),
            watch: None,
            _held: plain::Held::new(path),
        }
    }

    /// Counts in `watch` what is done with the file from now on: set before the first connection is made, so that
    /// the migrations, which each run once, are not.
    pub fn watched(mut self, watch: Option<Arc<Watch>>) -> Self {
        self.watch = watch;
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn lend(&self, writer: bool, patience: Option<Duration>) -> Result<Lent<'_>> {
        let deadline = patience.map(|patience| Instant::now() + patience);
        let mut pool = lock(&self.pool);
        let free = |pool: &Pool| match writer {
            true => !pool.writing,
            false => pool.readers < self.tuning.readers,
        };
        while !free(&pool) {
            pool = match deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()))
            {
                None => self
                    .freed
                    .wait(pool)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(Duration::ZERO) => return Err(Error::WorkspaceBusy),
                Some(left) => {
                    let waited = self.freed.wait_timeout(pool, left);
                    waited.unwrap_or_else(PoisonError::into_inner).0
                }
            };
        }
        let connection = if writer {
            pool.writing = true;
            pool.writer.take()
        } else {
            pool.readers += 1;
            pool.idle.pop()
        };
        drop(pool);
        // From here on it goes back, also if it cannot be opened.
        let mut lent = Lent {
            db: self,
            connection,
            writer,
        };
        if lent.connection.is_none() {
            lent.connection = Some(self.connect(writer)?);
        }
        Ok(lent)
    }

    fn connect(&self, writer: bool) -> Result<Connection> {
        let access = match writer {
            true => OpenFlags::SQLITE_OPEN_READ_WRITE,
            false => OpenFlags::SQLITE_OPEN_READ_ONLY,
        };
        // Never created here: a file that is gone is an error, and not an empty workspace.
        let connection =
            Connection::open_with_flags(&self.path, access | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        configure(&connection)?;
        connection.pragma_update(None, "cache_size", -self.tuning.cache_kb)?;
        // Nothing here can name another file.
        connection.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
        if writer {
            self.sync_every_commit(&connection, self.tuning.durable)?;
        }
        if let Some(watch) = &self.watch {
            watch.attach(&connection)?;
        }
        Ok(connection)
    }

    fn sync_every_commit(&self, connection: &Connection, every: bool) -> Result<()> {
        let synchronous = if every { "FULL" } else { "NORMAL" };
        Ok(connection.pragma_update(None, "synchronous", synchronous)?)
    }

    /// Runs `f` on a consistent snapshot that cannot be written to.
    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut lent = self.lend(false, self.tuning.patience)?;
        let reading = self.watch.as_ref().map(|watch| watch.reads());
        let connection = lent.connection.as_mut().expect("lent with a connection");
        let result = connection
            .transaction()
            .map_err(Error::from)
            .and_then(|tx| f(&tx));
        drop(reading);
        drop(lent);
        self.tell();
        result
    }

    /// Runs `f` in the write transaction of this file, committed if it returns Ok. With `durable`, on the disk
    /// too before this returns.
    fn write<T>(
        &self,
        patience: Option<Duration>,
        durable: bool,
        f: impl FnOnce(Transaction) -> Result<T>,
    ) -> Result<T> {
        let wanted = watch::timer(self.watch.as_ref());
        let mut had = None;
        let mut lent = self.lend(true, patience)?;
        let connection = lent.connection.as_mut().expect("lent with a connection");
        let more = durable && !self.tuning.durable;
        if more {
            self.sync_every_commit(connection, true)?;
        }
        let result = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(Error::from)
            .and_then(|tx| {
                had = watch::timer(self.watch.as_ref());
                f(tx)
            });
        if more {
            self.sync_every_commit(connection, false)?;
        }
        drop(lent);
        // Refused or not, it had the writer until its transaction ended.
        if let (Some(watch), Some(wanted), Some(had)) = (&self.watch, wanted, had) {
            watch.wrote(had - wanted, had.elapsed());
        }
        self.tell();
        result
    }

    /// Is the only writer for a moment, once whoever writes now has ended, here or in another process, and writes nothing.
    fn wait_for_writers(&self, until: Instant) -> Result<()> {
        let left = || until.saturating_duration_since(Instant::now());
        let lent = self.lend(true, Some(left()))?;
        let writer = lent.connection.as_ref().expect("lent with a connection");
        writer.busy_timeout(left())?;
        let waited = writer.execute_batch("BEGIN IMMEDIATE; ROLLBACK");
        writer.busy_timeout(PATIENCE)?;
        Ok(waited?)
    }

    /// How many pages of the write-ahead log are not in the file yet. Asks, and does nothing about it. SQLite
    /// answers only outside of transactions and on a connection that can write, which is not waited for: None if
    /// something is being written.
    pub fn log_waiting(&self) -> Option<u64> {
        let lent = self.lend(true, Some(Duration::ZERO)).ok()?;
        let writer = lent.connection.as_ref().expect("lent with a connection");
        let counts = |row: &rusqlite::Row| Ok((row.get::<_, i64>(1)?, row.get::<_, i64>(2)?));
        let found = writer.query_row("PRAGMA wal_checkpoint(NOOP)", [], counts);
        let (all, done) = found.ok()?;
        u64::try_from(all - done).ok()
    }

    fn tell(&self) {
        if let Some(watch) = &self.watch {
            watch.tell();
        }
    }

    /// `write`, for the platform's.
    pub(crate) fn write_platform<T>(
        &self,
        f: impl FnOnce(&PlatformTx) -> Result<T>,
    ) -> Result<(T, Decided)> {
        Inside::assert_none("the platform's writer");
        self.write(self.tuning.patience, true, |tx| {
            let tx = PlatformTx {
                tx,
                owed: RefCell::default(),
                touched: RefCell::default(),
                changes: RefCell::default(),
            };
            let value = f(&tx)?;
            let tasks = tx.owed.take().write(&tx)?;
            tx.tx.commit()?;
            let mut touched = tx.touched.into_inner();
            touched.extend(tasks.iter().map(|(workspace, _)| workspace.clone()));
            touched.sort_unstable();
            touched.dedup();
            let decided = Decided {
                tasks,
                touched,
                changes: tx.changes.into_inner(),
            };
            Ok((value, decided))
        })
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        // The last one to close puts the -wal into the file, which a reader may not.
        lock(&self.pool).idle.clear();
    }
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        let mut pool = lock(&self.db.pool);
        let extra = if self.writer {
            pool.writing = false;
            pool.writer = self.connection.take();
            None
        } else {
            pool.readers -= 1;
            match self.connection.take() {
                Some(reader) if pool.idle.len() < self.db.tuning.idle => {
                    pool.idle.push(reader);
                    None
                }
                extra => extra,
            }
        };
        drop(pool);
        self.db.freed.notify_all();
        // Closed when nobody waits for the lock.
        drop(extra);
    }
}

/// A write transaction of a workspace's file. Derefs to `Connection`; that it recorded events is announced on commit.
pub struct WriteTx<'c> {
    tx: Transaction<'c>,
    /// Whether it recorded an event.
    pub(crate) recorded: Cell<bool>,
    /// Who changed something: one for each event of a change.
    pub(crate) changes: RefCell<Vec<Actor>>,
}

impl Deref for WriteTx<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.tx
    }
}

/// A write transaction of the platform. What it decides about a workspace, that workspace's file hears of from
/// a task, which is written here and done after the commit (`service::tasks`).
pub struct PlatformTx<'c> {
    tx: Transaction<'c>,
    pub(crate) owed: RefCell<Owed>,
    /// The workspaces where somebody may do less than before, or whose open pages have to look again.
    pub(crate) touched: RefCell<Vec<String>>,
    /// Who changed something, and in which workspace: one for each event.
    pub(crate) changes: RefCell<Vec<(Actor, String)>>,
}

impl Deref for PlatformTx<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.tx
    }
}

/// What a platform transaction leaves to do once it is committed.
pub(crate) struct Decided {
    /// The workspace and the id of each task.
    pub tasks: Vec<(String, String)>,
    /// Every workspace that it has to do with, the ones of the tasks included.
    pub touched: Vec<String>,
    pub changes: Vec<(Actor, String)>,
}

/// How long a connection waits for another process that is writing.
const PATIENCE: Duration = Duration::from_secs(5);

fn configure(connection: &Connection) -> Result<()> {
    connection.busy_timeout(PATIENCE)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    connection.set_prepared_statement_cache_capacity(64);
    Ok(())
}

/// Creates an empty database that only its owner can read, in WAL. Refused if there is a file already.
pub(crate) fn create(path: &Path) -> Result<Connection> {
    os::private_sqlite_files().map_err(Error::internal)?;
    plain::write_new(path, b"").map_err(Error::internal)?;
    let connection = Connection::open(path)?;
    configure(&connection)?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    Ok(connection)
}

thread_local! {
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

/// Says that this thread is in a workspace's file, for as long as it is there.
struct Inside;

impl Inside {
    fn enter() -> Self {
        Self::assert_none("another workspace's file");
        INSIDE.set(true);
        Self
    }

    fn assert_none(what: &str) {
        debug_assert!(
            !INSIDE.get(),
            "inside a workspace's file, and wants {what}: two of these could wait for each other"
        );
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        INSIDE.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TUNING: Tuning = Tuning {
        readers: 2,
        idle: 1,
        patience: Some(Duration::from_millis(50)),
        cache_kb: 512,
        durable: false,
    };

    fn db(folder: &Path) -> Db {
        let path = folder.join("a.db");
        create(&path)
            .unwrap()
            .execute_batch("CREATE TABLE t (n)")
            .unwrap();
        Db::new(&path, TUNING)
    }

    #[test]
    fn readers_are_bounded_and_whoever_waits_too_long_is_told() {
        let folder = tempfile::tempdir().unwrap();
        let db = db(folder.path());
        db.read(|_| {
            db.read(|_| {
                let third = db.read(|_| Ok(()));
                assert!(matches!(third, Err(Error::WorkspaceBusy)), "{third:?}");
                Ok(())
            })
        })
        .unwrap();
        // They are back, and only one stays open.
        db.read(|_| Ok(())).unwrap();
        assert_eq!(lock(&db.pool).idle.len(), 1);
        assert_eq!(lock(&db.pool).readers, 0);
    }

    #[test]
    fn a_panic_gives_the_writer_back_and_undoes_what_it_did() {
        let folder = tempfile::tempdir().unwrap();
        let db = db(folder.path());
        let write = || {
            db.write(None, false, |tx| -> Result<()> {
                tx.execute("INSERT INTO t VALUES (1)", [])?;
                panic!("in the middle");
            })
        };
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(write)).is_err());
        db.write(TUNING.patience, true, |tx| {
            let rows: i64 = tx.query_row("SELECT count(*) FROM t", [], |row| row.get(0))?;
            assert_eq!(rows, 0);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn no_connection_can_name_another_file() {
        let folder = tempfile::tempdir().unwrap();
        let db = db(folder.path());
        let attach = "ATTACH ':memory:' AS other";
        assert!(db.read(|db| Ok(db.execute(attach, [])?)).is_err());
    }
}
