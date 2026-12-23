//! SQLite: one writer, a few pooled readers, WAL.
//!
//! Everything here blocks. HTTP handlers go through `App::call`, which moves to a blocking thread.

pub mod watch;

use std::cell::RefCell;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use crate::service::Actor;
use crate::{Error, Result, os, time::Timestamp};
use watch::Watch;

/// Every `migrations/*.sql`, by name (see build.rs).
static MIGRATIONS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/migrations.rs"));

const IDLE_READERS: usize = 8;

pub struct Db {
    path: PathBuf,
    writer: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
    /// None: nothing is counted.
    watch: Option<Arc<Watch>>,
}

/// A write transaction. Derefs to `Connection`; events recorded in it are announced on commit.
pub struct WriteTx<'c> {
    tx: Transaction<'c>,
    pub(crate) touched: RefCell<Vec<String>>,
    /// Who changed something, and in which workspace: one for each event recorded.
    pub(crate) changes: RefCell<Vec<(Actor, String)>>,
}

/// What a write transaction did that is told of once it is committed.
pub(crate) struct Committed {
    pub touched: Vec<String>,
    pub changes: Vec<(Actor, String)>,
}

impl Deref for WriteTx<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.tx
    }
}

/// A panic while holding the lock rolled its transaction back, so the connection is still good.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Db {
    /// Opens the database, creating it if needed, and applies pending migrations.
    pub fn open(path: &Path, watch: Option<Arc<Watch>>) -> Result<Self> {
        os::private_sqlite_files().map_err(Error::internal)?;
        let mut writer = Connection::open(path)?;
        configure(&writer)?;
        writer.pragma_update(None, "journal_mode", "WAL")?;
        writer.pragma_update(None, "synchronous", "NORMAL")?;
        migrate(&mut writer)?;
        // Not the migrations: each runs once.
        if let Some(watch) = &watch {
            watch.attach(&mut writer)?;
        }
        Ok(Self {
            path: path.to_owned(),
            writer: Mutex::new(writer),
            readers: Mutex::default(),
            watch,
        })
    }

    /// Runs `f` on a consistent snapshot that cannot be written to.
    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let _reading = self.watch.as_ref().map(|watch| watch.reads());
        let pooled = lock(&self.readers).pop();
        let mut reader = match pooled {
            Some(reader) => reader,
            None => {
                let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
                let mut reader = Connection::open_with_flags(&self.path, flags)?;
                configure(&reader)?;
                if let Some(watch) = &self.watch {
                    watch.attach(&mut reader)?;
                }
                reader
            }
        };
        let result = f(&*reader.transaction()?);
        let mut readers = lock(&self.readers);
        if readers.len() < IDLE_READERS {
            readers.push(reader);
        }
        drop(readers);
        self.tell();
        result
    }

    /// Runs `f` in a write transaction: committed if it returns Ok, rolled back otherwise.
    /// Returns what it did along with the result.
    pub(crate) fn write<T>(&self, f: impl FnOnce(&WriteTx) -> Result<T>) -> Result<(T, Committed)> {
        let wanted = watch::timer(self.watch.as_ref());
        let mut had = None;
        let mut writer = lock(&self.writer);
        let done = transact(&mut writer, f, || had = watch::timer(self.watch.as_ref()));
        drop(writer);
        // Refused or not, it had the writer until its transaction ended.
        if let (Some(watch), Some(wanted), Some(had)) = (&self.watch, wanted, had) {
            watch.wrote(had - wanted, had.elapsed());
        }
        self.tell();
        done
    }

    /// How many pages of the write-ahead log are not in the file yet. Asks, and does nothing about it. SQLite
    /// answers only outside of transactions and on a connection that can write, which is not waited for: None if
    /// something is being written.
    pub fn log_waiting(&self) -> Option<u64> {
        let writer = match self.writer.try_lock() {
            Ok(writer) => writer,
            Err(TryLockError::Poisoned(writer)) => writer.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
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
}

/// One write transaction, over by the time it returns. `begun` is told once it has begun.
fn transact<T>(
    writer: &mut Connection,
    f: impl FnOnce(&WriteTx) -> Result<T>,
    begun: impl FnOnce(),
) -> Result<(T, Committed)> {
    let tx = WriteTx {
        tx: writer.transaction_with_behavior(TransactionBehavior::Immediate)?,
        touched: RefCell::default(),
        changes: RefCell::default(),
    };
    begun();
    let value = f(&tx)?;
    tx.tx.commit()?;
    let committed = Committed {
        touched: tx.touched.into_inner(),
        changes: tx.changes.into_inner(),
    };
    Ok((value, committed))
}

fn configure(connection: &Connection) -> Result<()> {
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.pragma_update(None, "foreign_keys", true)?;
    connection.set_prepared_statement_cache_capacity(64);
    Ok(())
}

/// Applies the migrations this database has not seen, in name order. Tracked by name rather than
/// by number, so branches developed in parallel can each add their own.
fn migrate(connection: &mut Connection) -> Result<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            name TEXT PRIMARY KEY, applied_at INTEGER NOT NULL
        ) STRICT",
    )?;
    for (name, sql) in MIGRATIONS {
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let applied: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM schema_migrations WHERE name = ?1)",
            [name],
            |row| row.get(0),
        )?;
        if !applied {
            tx.execute_batch(sql)
                .map_err(|error| Error::internal(anyhow::anyhow!("migration {name}: {error}")))?;
            tx.execute(
                "INSERT INTO schema_migrations (name, applied_at) VALUES (?1, ?2)",
                (name, Timestamp::now()),
            )?;
            tx.commit()?;
        }
    }
    Ok(())
}
