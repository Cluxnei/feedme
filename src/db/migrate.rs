//! Bringing a file to the schema of this version.

use std::path::Path;
use std::time::Duration;

use rusqlite::backup::Backup;
use rusqlite::{Connection, ErrorCode, TransactionBehavior};

use crate::{Error, Result, os, time::Timestamp};

/// The migrations of a kind of file, by name (see build.rs). `user_version` says how many of them a file has, so
/// that finding out that there is nothing to do is reading one number.
pub struct Schema {
    pub migrations: &'static [(&'static str, &'static str)],
}

impl Schema {
    /// Applies those that the file does not have, all of them or none. A file from a later version is refused.
    ///
    /// Before that, a file that has some already is copied to `undo`: what a version that fails goes back to.
    /// Whether anything was applied is the answer.
    pub fn apply(&self, connection: &mut Connection, undo: Option<&Path>) -> Result<bool> {
        let there = self.applied(connection)?;
        if there == self.migrations.len() {
            return Ok(false);
        }
        if let Some(undo) = undo
            && there > 0
            && !undo.exists()
        {
            copy(connection, undo)?;
        }
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Again: another process may have been faster.
        let there = self.applied(&tx)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                name TEXT PRIMARY KEY, applied_at INTEGER NOT NULL
            ) STRICT",
        )?;
        for (name, sql) in &self.migrations[there..] {
            tx.execute_batch(sql)
                .map_err(|error| at_fault(name, error))?;
            tx.execute(
                "INSERT INTO schema_migrations (name, applied_at) VALUES (?1, ?2)",
                (name, Timestamp::now()),
            )?;
        }
        tx.pragma_update(None, "user_version", self.migrations.len() as i64)?;
        tx.commit()?;
        Ok(true)
    }

    fn applied(&self, connection: &Connection) -> Result<usize> {
        let there: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match usize::try_from(there) {
            Ok(there) if there <= self.migrations.len() => Ok(there),
            _ => Err(Error::internal(VersionAtFault(format!(
                "it is from a later version of feedme than this one, {}",
                env!("CARGO_PKG_VERSION")
            )))),
        }
    }
}

/// Why a file that is whole does not open with this version: another one may open it.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct VersionAtFault(String);

fn at_fault(migration: &str, error: rusqlite::Error) -> Error {
    let what = format!("migration {migration}: {error}");
    match error.sqlite_error_code() {
        // Of the file, or of the disk.
        Some(
            ErrorCode::DatabaseCorrupt
            | ErrorCode::NotADatabase
            | ErrorCode::SystemIoFailure
            | ErrorCode::DiskFull
            | ErrorCode::CannotOpen
            | ErrorCode::PermissionDenied
            | ErrorCode::ReadOnly
            | ErrorCode::DatabaseBusy
            | ErrorCode::DatabaseLocked,
        ) => Error::internal(anyhow::Error::new(error).context(what)),
        _ => Error::internal(VersionAtFault(what)),
    }
}

/// Puts all of a database, as it is at one moment, in place of what another one has.
pub fn copy_to(from: &Connection, target: &mut Connection) -> Result<()> {
    // In one step, however many pages there are, so that it is one moment and nobody's write starts it again.
    Ok(Backup::new(from, target)?.run_to_completion(i32::MAX, Duration::from_millis(50), None)?)
}

/// A whole copy of an open database, on the disk before it gets its name.
pub fn copy(from: &Connection, to: &Path) -> Result<()> {
    let folder = to.parent().expect("a file in a folder");
    os::private_directory(folder).map_err(Error::internal)?;
    let name = to.file_name().expect("a file").to_string_lossy();
    let partial = folder.join(format!(".{name}.{}.partial", std::process::id()));
    remove(&partial)?;
    os::private_sqlite_files().map_err(Error::internal)?;
    super::plain::write_new(&partial, b"").map_err(Error::internal)?;
    let copied = (|| {
        let mut target = Connection::open(&partial)?;
        copy_to(from, &mut target)?;
        // One file, without a -wal beside it.
        target.pragma_update(None, "journal_mode", "DELETE")?;
        drop(target);
        sync(&partial)?;
        std::fs::rename(&partial, to).map_err(Error::internal)?;
        os::sync_directory(folder).map_err(Error::internal)
    })();
    if copied.is_err() {
        let _ = remove(&partial);
    }
    copied
}

/// Puts what was written to a file on the disk.
pub fn sync(path: &Path) -> Result<()> {
    super::plain::sync(path).map_err(Error::internal)
}

/// Deletes a database and what SQLite put beside it, if they are there.
pub fn remove(path: &Path) -> Result<()> {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        match std::fs::remove_file(name) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(Error::internal(error));
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::create;

    const ONE: &[(&str, &str)] = &[("0001", "CREATE TABLE a (n); INSERT INTO a VALUES (1);")];
    const TWO: &[(&str, &str)] = &[ONE[0], ("0002", "ALTER TABLE a ADD COLUMN m;")];
    const BAD: &[(&str, &str)] = &[ONE[0], TWO[1], ("0003", "UPDATE nothing SET n = 1;")];

    fn columns(path: &Path) -> i64 {
        let sql = "SELECT count(*) FROM pragma_table_info('a')";
        let db = Connection::open(path).unwrap();
        db.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    #[test]
    fn a_file_is_copied_before_it_changes_and_changes_whole_or_not_at_all() {
        let folder = tempfile::tempdir().unwrap();
        let (path, undo) = (
            folder.path().join("a.db"),
            folder.path().join("undo/2.1.0/a.db"),
        );
        let mut db = create(&path).unwrap();
        // A new file has nothing to go back to.
        assert!(
            Schema { migrations: ONE }
                .apply(&mut db, Some(&undo))
                .unwrap()
        );
        assert!(!undo.exists());
        assert!(
            !Schema { migrations: ONE }
                .apply(&mut db, Some(&undo))
                .unwrap()
        );

        let error = Schema { migrations: BAD }.apply(&mut db, Some(&undo));
        assert!(format!("{:?}", error.unwrap_err()).contains("0003"));
        assert_eq!((columns(&path), columns(&undo)), (1, 1));

        assert!(
            Schema { migrations: TWO }
                .apply(&mut db, Some(&undo))
                .unwrap()
        );
        assert_eq!((columns(&path), columns(&undo)), (2, 1));
        // The version before does not know what the later one did.
        let error = Schema { migrations: ONE }.apply(&mut db, None).unwrap_err();
        assert!(format!("{error:?}").contains("later version"), "{error:?}");
    }
}
