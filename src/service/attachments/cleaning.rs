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

use super::{checking, content, key, kinds, store_error, thumbnail_key};
use crate::db::WriteTx;
use crate::service::query_all;
use crate::service::upkeep::{self, What};
use crate::store::{Store, StoreError};
use crate::time::Timestamp;
use crate::{App, Error, Result};

const HOUR: i64 = 60 * 60;
/// An upload that began less than this ago may still be attached, whoever wants the room and whatever the
/// settings say. It takes seconds: from when all of it has arrived to when it is in the store.
const UPLOADING: i64 = HOUR;
/// One that is younger than this may only be newer than what was read of the database.
const SETTLED: i64 = 24 * HOUR;

/// Has the bytes under this id deleted when it is time, unless they are attached by then.
pub(super) fn queue(tx: &WriteTx, app: &App, workspace: &str, id: &str, size: i64) -> Result<()> {
    queue_for(tx, app.config().keep_removed_days, workspace, id, size)
}

pub(super) fn queue_for(
    tx: &WriteTx,
    keep_days: u32,
    workspace: &str,
    id: &str,
    size: i64,
) -> Result<()> {
    let wait = i64::from(keep_days) * 24 * HOUR;
    tx.execute(
        "INSERT OR IGNORE INTO unattached_files (id, project_id, size, delete_after)
         VALUES (?1, ?2, ?3, ?4)",
        (id, workspace, size, Timestamp::now().plus_seconds(wait)),
    )?;
    Ok(())
}

fn is_attached(connection: &Connection, id: &str) -> Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM attachments WHERE id = ?1)";
    Ok(connection.query_row(sql, [id], |row| row.get(0))?)
}

/// `queue`, for bytes that are about to be stored, before they are.
pub(super) fn begin(tx: &WriteTx, app: &App, workspace: &str, id: &str, size: i64) -> Result<()> {
    queue(tx, app, workspace, id, size)?;
    let sql = "UPDATE unattached_files SET uploading = ?2 WHERE id = ?1";
    tx.execute(sql, (id, Timestamp::now()))?;
    Ok(())
}

/// Takes an upload out of the queue, in the transaction that attaches it. Refused if its bytes were
/// given up meanwhile, and may be gone.
pub(super) fn end(tx: &WriteTx, id: &str) -> Result<()> {
    let sql = "DELETE FROM unattached_files WHERE id = ?1 AND uploading IS NOT NULL";
    if tx.execute(sql, [id])? == 1 {
        return Ok(());
    }
    Err(Error::Conflict(
        "the upload took too long: send the file again".into(),
    ))
}

/// The opposite of `end`, for an upload that will not be attached: its bytes, or what arrived of them, are due now.
pub(super) fn give_up(app: &App, workspace: &str, id: &str) {
    let marked = app.upkeep_write(workspace, |tx| {
        let sql = "UPDATE unattached_files SET uploading = NULL, delete_after = ?2 WHERE id = ?1";
        tx.execute(sql, (id, Timestamp::now()))?;
        Ok(())
    });
    if let Err(error) = marked {
        tracing::warn!("a file that was not attached stays for now: {error}");
    }
}

/// Deletes the bytes whose time has come, or of every removed file if `now`. Never of an upload under way. One that the
/// store does not delete is tried again in an hour. Returns how many files it deleted.
pub fn delete_due(app: &App, now: bool) -> Result<usize> {
    let workspaces = match now {
        true => upkeep::active(app)?,
        false => upkeep::due(app, What::Files)?,
    };
    let mut deleted = 0;
    let mut failed = None;
    for workspace in upkeep::round(app, workspaces) {
        // What is wrong with one does not keep the others' files.
        if let Err(error) = delete_due_in(app, &workspace, now, &mut deleted) {
            failed = Some((workspace, error));
        }
    }
    match failed {
        None => Ok(deleted),
        Some((workspace, error)) => {
            let done =
                format!("{deleted} files were deleted, and not all of the workspace {workspace}");
            Err(left_out(&done, error))
        }
    }
}

/// What was done, in an error about one workspace whose file does not open: the others are done by then.
fn left_out(done: &str, error: Error) -> Error {
    match error {
        Error::WorkspaceUnavailable(cause) => {
            Error::WorkspaceUnavailable(cause.context(done.to_owned()))
        }
        Error::Internal(cause) => Error::Internal(cause.context(done.to_owned())),
        other => other,
    }
}

fn delete_due_in(app: &App, workspace: &str, now: bool, deleted: &mut usize) -> Result<()> {
    let mut failed = None;
    let mut last = String::new();
    loop {
        let due: Vec<String> = app.upkeep_read(workspace, |connection| {
            query_all(
                connection,
                "SELECT id FROM unattached_files
                 WHERE id > ?1 AND (?2 OR delete_after <= ?3) AND (uploading IS NULL OR uploading <= ?4)
                 ORDER BY id LIMIT 100",
                (
                    &last,
                    now,
                    Timestamp::now(),
                    Timestamp::now().plus_seconds(-UPLOADING),
                ),
                |row| row.get(0),
            )
        })?;
        if due.is_empty() {
            break;
        }
        for id in due {
            // Each may be a call to a store far away.
            if app.is_stopping() {
                return failed.map_or(Ok(()), Err);
            }
            match delete_now(app, workspace, &id) {
                Ok(()) => *deleted += 1,
                Err(error) => failed = Some(error),
            }
            last = id;
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Deletes the bytes under an id that is not attached, or has it tried again in an hour.
pub(super) fn delete_now(app: &App, workspace: &str, id: &str) -> Result<()> {
    // From here on `end` refuses it, and ids are not used again: it cannot be attached while, or after, its
    // bytes are deleted.
    let attached = app.upkeep_write(workspace, |tx| {
        let sql = "UPDATE unattached_files SET uploading = NULL WHERE id = ?1";
        tx.execute(sql, [id])?;
        is_attached(tx, id)
    })?;
    let gone = if attached {
        Ok(())
    } else {
        let small = app.store().delete(&thumbnail_key(workspace, id));
        small.and_then(|()| app.store().delete(&key(workspace, id)))
    };
    app.upkeep_write(workspace, |tx| {
        match gone {
            Ok(()) => tx.execute("DELETE FROM unattached_files WHERE id = ?1", [id])?,
            Err(_) => {
                let sql = "UPDATE unattached_files SET delete_after = ?2 WHERE id = ?1";
                tx.execute(sql, (id, Timestamp::now().plus_seconds(HOUR)))?
            }
        };
        Ok(())
    })?;
    gone.map_err(store_error)
}

/// Finds what is in the store but in no workspace's file, and has it deleted when a removed file would be: what
/// a restored database never knew. Only looks under the workspaces that are here, so what else is in a bucket is safe,
/// and so are the files of one that does not open. Returns how many it found.
pub fn find_orphans(app: &App) -> Result<usize> {
    let mut found = 0;
    let mut failed = None;
    for workspace in upkeep::round(app, upkeep::active(app)?) {
        match find_orphans_of(app, &workspace) {
            Ok(count) => found += count,
            // The store is everybody's: there is no use in asking it for the next.
            Err(error @ Error::StorageDown(_)) => return Err(error),
            Err(error) => failed = Some(error),
        }
    }
    failed.map_or(Ok(found), Err)
}

fn find_orphans_of(app: &App, workspace: &str) -> Result<usize> {
    let settled = Timestamp::now().plus_seconds(-SETTLED);
    let mut sizes: HashMap<String, u64> = HashMap::new();
    for object in app.store().list(workspace).map_err(store_error)? {
        let name = object.key.rsplit('/').next().unwrap_or_default();
        let id = name.strip_suffix("-thumbnail").unwrap_or(name);
        if object.modified < settled {
            *sizes.entry(id.to_owned()).or_default() += object.size;
        }
    }
    if sizes.is_empty() {
        return Ok(0);
    }
    let orphans = app.upkeep_read(workspace, |connection| {
        let mut orphans = Vec::new();
        for (id, size) in sizes {
            if !is_known(connection, &id)? {
                orphans.push((id, size));
            }
        }
        Ok(orphans)
    })?;
    if !orphans.is_empty() {
        app.upkeep_write(workspace, |tx| {
            for (id, size) in &orphans {
                if !is_known(tx, id)? {
                    queue(tx, app, workspace, id, *size as i64)?;
                }
            }
            Ok(())
        })?;
    }
    Ok(orphans.len())
}

/// Whether a file with this id is attached, or waits to be deleted.
fn is_known(connection: &Connection, id: &str) -> Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM unattached_files WHERE id = ?1)";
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

/// Copies every file that the workspaces know from one store to another, removed ones that are still
/// kept included, and reads each back to check it. One that was attached before there were checks is looked
/// at on the way, and marked: it is read anyway. What is there already is checked and not copied
/// again, so it can be stopped and run again, and run once more after feedme is stopped, for what
/// came meanwhile. Deletes nothing. If the file of a workspace does not open, it says so after the others are done.
pub fn copy(
    app: &App,
    from: &dyn Store,
    to: &dyn Store,
    mut progress: impl FnMut(&Copied),
) -> Result<Copied> {
    let mut done = Copied::default();
    let mut failed = None;
    for workspace in upkeep::active(app)? {
        match copy_of(app, &workspace, (from, to), &mut done, &mut progress) {
            Err(error @ Error::WorkspaceUnavailable(_)) => {
                let others = format!(
                    "the files of the others are copied, and not those of the workspace {workspace}"
                );
                failed = Some(left_out(&others, error));
            }
            copied => copied?,
        }
    }
    failed.map_or(Ok(done), Err)
}

fn copy_of(
    app: &App,
    workspace: &str,
    (from, to): (&dyn Store, &dyn Store),
    done: &mut Copied,
    progress: &mut impl FnMut(&Copied),
) -> Result<()> {
    let mut last = String::new();
    loop {
        // Thumbnails have no hash of their own, nor do removed files: those are compared.
        let files = app.upkeep_read(workspace, |connection| {
            query_all(
                connection,
                "SELECT id, sha256, thumbnail IS NOT NULL, name, type, width IS NOT NULL, checked
                 FROM attachments WHERE id > ?1
                 UNION ALL
                 SELECT id, NULL, 1, '', '', 0, 0 FROM unattached_files WHERE id > ?1
                 ORDER BY id LIMIT 100",
                [&last],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, bool>(2)?,
                        (
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, bool>(5)?,
                            row.get::<_, i64>(6)?,
                        ),
                    ))
                },
            )
        })?;
        if files.is_empty() {
            return Ok(());
        }
        for (id, sha256, small, (name, kind, shown, checked)) in files {
            let removed = sha256.is_none();
            if !removed
                && checked < kinds::VERSION
                && let Ok(bytes) = from.get(&key(workspace, &id), None)
            {
                let examined = checking::look_again(&name, &kind, shown, &bytes);
                app.upkeep_write(workspace, |tx| checking::keep(tx, &id, &examined))?;
            }
            let mut keys = vec![(key(workspace, &id), sha256)];
            keys.extend(small.then(|| (thumbnail_key(workspace, &id), None)));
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
            progress(done);
        }
    }
}

fn is_whole(bytes: &[u8], sha256: &str) -> bool {
    content::hash(bytes) == sha256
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
