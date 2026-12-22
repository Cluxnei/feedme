//! What happens in the store after a file is gone from the database, and moving it all to another store.
//!
//! Nothing is deleted from the store until some weeks after it stopped being referred to. A backup of the
//! database has no bytes in it: restored, it must still find those of the files that were removed since.
//! And if the restore is undone, so must the database that comes back, with files that the restored one
//! never knew. So an object that nothing refers to waits as long, from when it is found.
//!
//! These act for nobody, as `claims::log_expired` does: the server and the operator call them.

use std::collections::HashMap;

use rusqlite::Connection;
use sha2::{Digest, Sha256};

use super::{key, store_error, thumbnail_key};
use crate::db::WriteTx;
use crate::service::query_all;
use crate::store::{Store, StoreError};
use crate::time::Timestamp;
use crate::{App, Error, Result};

const HOUR: i64 = 60 * 60;
/// An object without a row that is younger than this may be about to get it.
const SETTLED: i64 = 24 * HOUR;

/// Has the bytes of a removed file deleted, when it is time.
pub(super) fn queue(tx: &WriteTx, app: &App, workspace: &str, id: &str, size: i64) -> Result<()> {
    let wait = i64::from(app.config().keep_removed_days) * 24 * HOUR;
    tx.execute(
        "INSERT OR IGNORE INTO removed_files (id, workspace_id, size, delete_after)
         VALUES (?1, ?2, ?3, ?4)",
        (id, workspace, size, Timestamp::now().plus_seconds(wait)),
    )?;
    Ok(())
}

fn is_attached(connection: &Connection, id: &str) -> Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM attachments WHERE id = ?1)";
    Ok(connection.query_row(sql, [id], |row| row.get(0))?)
}

/// Deletes the bytes whose time has come, or of every removed file if `now`. One that the store does not
/// delete is tried again in an hour. Returns how many files it deleted.
pub fn delete_due(app: &App, now: bool) -> Result<usize> {
    let mut deleted = 0;
    let mut failed = None;
    let mut last = String::new();
    loop {
        let due = app.read(|connection| {
            query_all(
                connection,
                "SELECT id, workspace_id FROM removed_files
                 WHERE id > ?1 AND (?2 OR delete_after <= ?3) ORDER BY id LIMIT 100",
                (&last, now, Timestamp::now()),
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
        })?;
        if due.is_empty() {
            break;
        }
        for (id, workspace) in due {
            // Ids are not used again, so this cannot change before the bytes are deleted.
            let attached = app.read(|connection| is_attached(connection, &id))?;
            let gone = if attached {
                Ok(())
            } else {
                let store = app.store();
                let small = store.delete(&thumbnail_key(&workspace, &id));
                small.and_then(|()| store.delete(&key(&workspace, &id)))
            };
            match gone {
                Ok(()) => {
                    app.write(|tx| {
                        tx.execute("DELETE FROM removed_files WHERE id = ?1", [&id])?;
                        Ok(())
                    })?;
                    deleted += usize::from(!attached);
                }
                Err(error) => {
                    let later = Timestamp::now().plus_seconds(HOUR);
                    app.write(|tx| {
                        let sql = "UPDATE removed_files SET delete_after = ?2 WHERE id = ?1";
                        tx.execute(sql, (&id, later))?;
                        Ok(())
                    })?;
                    failed = Some(error);
                }
            }
            last = id;
        }
    }
    failed.map_or(Ok(deleted), |error| Err(store_error(error)))
}

/// Finds what is in the store but in no table, and has it deleted when a removed file would be: what a
/// crash left between the store and the database, and what a restored database never knew. Only looks
/// under the workspaces that are here, so what else is in a bucket is safe. Returns how many it found.
pub fn find_orphans(app: &App) -> Result<usize> {
    let workspaces = app.read(|connection| {
        let sql = "SELECT id FROM workspaces";
        query_all(connection, sql, [], |row| row.get::<_, String>(0))
    })?;
    let settled = Timestamp::now().plus_seconds(-SETTLED);
    let mut found = 0;
    for workspace in workspaces {
        let mut sizes: HashMap<String, u64> = HashMap::new();
        for object in app.store().list(&workspace).map_err(store_error)? {
            let name = object.key.rsplit('/').next().unwrap_or_default();
            let id = name.strip_suffix("-thumbnail").unwrap_or(name);
            if object.modified < settled {
                *sizes.entry(id.to_owned()).or_default() += object.size;
            }
        }
        let orphans = app.read(|connection| {
            let mut orphans = Vec::new();
            for (id, size) in sizes {
                if !is_known(connection, &id)? {
                    orphans.push((id, size));
                }
            }
            Ok(orphans)
        })?;
        found += orphans.len();
        if !orphans.is_empty() {
            app.write(|tx| {
                for (id, size) in &orphans {
                    if !is_known(tx, id)? {
                        queue(tx, app, &workspace, id, *size as i64)?;
                    }
                }
                Ok(())
            })?;
        }
    }
    Ok(found)
}

/// Whether a file with this id is attached, or waits to be deleted.
fn is_known(connection: &Connection, id: &str) -> Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM removed_files WHERE id = ?1)";
    let waits: bool = connection.query_row(sql, [id], |row| row.get(0))?;
    Ok(waits || is_attached(connection, id)?)
}

/// What a copy did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Copied {
    /// Objects that were copied now, and that were there already, as they should be.
    pub copied: usize,
    pub there: usize,
    /// The attachments that are missing or damaged where they come from.
    pub bad: Vec<String>,
}

/// Copies every file that the database knows from one store to another, removed ones that are still
/// kept included, and reads each back to check it. What is there already is checked and not copied
/// again, so it can be stopped and run again, and run once more after feedme is stopped, for what
/// came meanwhile. Deletes nothing.
pub fn copy(
    app: &App,
    from: &dyn Store,
    to: &dyn Store,
    mut progress: impl FnMut(&Copied),
) -> Result<Copied> {
    let mut done = Copied::default();
    let mut last = String::new();
    loop {
        // Thumbnails have no hash of their own, nor do removed files: those are compared.
        let files = app.read(|connection| {
            query_all(
                connection,
                "SELECT id, workspace_id, sha256, thumbnail IS NOT NULL FROM attachments WHERE id > ?1
                 UNION ALL
                 SELECT id, workspace_id, NULL, 1 FROM removed_files WHERE id > ?1
                 ORDER BY id LIMIT 100",
                [&last],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, bool>(3)?,
                    ))
                },
            )
        })?;
        if files.is_empty() {
            return Ok(done);
        }
        for (id, workspace, sha256, small) in files {
            let removed = sha256.is_none();
            let mut keys = vec![(key(&workspace, &id), sha256)];
            keys.extend(small.then(|| (thumbnail_key(&workspace, &id), None)));
            for (key, sha256) in keys {
                match copy_one(from, to, &key, sha256.as_deref()) {
                    Ok(true) => done.copied += 1,
                    Ok(false) => done.there += 1,
                    // It may never have had a thumbnail, or be deleted already.
                    Err(StoreError::Missing) if removed => {}
                    Err(StoreError::Missing) => done.bad.push(id.clone()),
                    Err(error) => return Err(Error::internal(error)),
                }
            }
            last = id;
            progress(&done);
        }
    }
}

fn is_whole(bytes: &[u8], sha256: &str) -> bool {
    let hash = Sha256::digest(bytes);
    let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    hash == sha256
}

/// Whether it had to be copied. `Missing` is also for one that is not what it was.
fn copy_one(
    from: &dyn Store,
    to: &dyn Store,
    key: &str,
    sha256: Option<&str>,
) -> Result<bool, StoreError> {
    let there = match to.get(key, None) {
        Ok(there) => Some(there),
        Err(StoreError::Missing) => None,
        Err(error) => return Err(error),
    };
    if let (Some(there), Some(sha256)) = (&there, sha256)
        && is_whole(there, sha256)
    {
        return Ok(false);
    }
    let bytes = from.get(key, None)?;
    if sha256.is_some_and(|sha256| !is_whole(&bytes, sha256)) {
        return Err(StoreError::Missing);
    }
    if there.is_some_and(|there| there == bytes) {
        return Ok(false);
    }
    to.put(key, &bytes)?;
    if to.get(key, None)? != bytes {
        return Err(StoreError::Failed(anyhow::anyhow!(
            "a file is not the same after it was copied"
        )));
    }
    Ok(true)
}
