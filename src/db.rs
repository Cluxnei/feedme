//! SQLite: one writer, a few pooled readers, WAL.
//!
//! Everything here blocks. HTTP handlers go through `App::call`, which moves to a blocking thread.

use std::cell::RefCell;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use crate::service::Actor;
use crate::{Error, Result, os, time::Timestamp};

/// Every `migrations/*.sql`, by name (see build.rs).
static MIGRATIONS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/migrations.rs"));

const IDLE_READERS: usize = 8;

pub struct Db {
    path: PathBuf,
    writer: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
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
    pub fn open(path: &Path) -> Result<Self> {
        os::private_sqlite_files().map_err(Error::internal)?;
        let mut writer = Connection::open(path)?;
        configure(&writer)?;
        writer.pragma_update(None, "journal_mode", "WAL")?;
        writer.pragma_update(None, "synchronous", "NORMAL")?;
        migrate(&mut writer)?;
        Ok(Self {
            path: path.to_owned(),
            writer: Mutex::new(writer),
            readers: Mutex::default(),
        })
    }

    /// Runs `f` on a consistent snapshot that cannot be written to.
    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let pooled = lock(&self.readers).pop();
        let mut reader = match pooled {
            Some(reader) => reader,
            None => {
                let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
                let reader = Connection::open_with_flags(&self.path, flags)?;
                configure(&reader)?;
                reader
            }
        };
        let result = f(&*reader.transaction()?);
        let mut readers = lock(&self.readers);
        if readers.len() < IDLE_READERS {
            readers.push(reader);
        }
        result
    }

    /// Runs `f` in a write transaction: committed if it returns Ok, rolled back otherwise.
    /// Returns what it did along with the result.
    pub(crate) fn write<T>(&self, f: impl FnOnce(&WriteTx) -> Result<T>) -> Result<(T, Committed)> {
        let mut writer = lock(&self.writer);
        let tx = WriteTx {
            tx: writer.transaction_with_behavior(TransactionBehavior::Immediate)?,
            touched: RefCell::default(),
            changes: RefCell::default(),
        };
        let value = f(&tx)?;
        tx.tx.commit()?;
        let committed = Committed {
            touched: tx.touched.into_inner(),
            changes: tx.changes.into_inner(),
        };
        Ok((value, committed))
    }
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
