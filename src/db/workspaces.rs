//! The files of the workspaces, opened when they are needed and closed again: never more than `Limits::open` at
//! once, however many workspaces there are.
//!
//! What goes wrong with one is its own. Its people are told that it is busy or cannot be opened, nobody waits for it
//! longer than a few seconds, and no more than `Limits::inside` at once: threads are everybody's.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use rusqlite::{Connection, ErrorCode, OpenFlags, Transaction};

use super::watch::Watches;
use super::{Db, Inside, Tuning, WORKSPACE, WriteTx, configure, create, lock, sync};
use crate::{Error, Result, os};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The most files open at once. In use, one takes some 0.6 MB and 5 to 9 descriptors.
    pub open: usize,
    /// The most threads at work in one of them, or waiting to be. All requests share 512: this leaves room for the others,
    /// and for who logs in, when several files are stuck.
    pub inside: usize,
    /// How long somebody waits for a file to be closed, when `open` are in use.
    pub patience: Duration,
    /// One that nobody used for so long is closed.
    pub idle: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            open: 64,
            inside: 32,
            patience: Duration::from_secs(2),
            idle: Duration::from_secs(5 * 60),
        }
    }
}

const TUNING: Tuning = Tuning {
    readers: 4,
    idle: 2,
    patience: Some(Duration::from_secs(10)),
    cache_kb: 512,
    // A power cut may take the last changes of a workspace, never part of one. Tasks are the exception.
    durable: false,
};

/// Whoever ends somebody's right to write waits so long for who is writing already (`Workspaces::settle`).
const SETTLING: Duration = Duration::from_secs(5);

/// After a file could not be opened, so long is everybody told so without trying again.
const BROKEN: Duration = Duration::from_secs(10);

pub struct Workspaces {
    folder: PathBuf,
    /// Where a file is copied to before a migration changes it.
    undo: PathBuf,
    limits: Limits,
    open: Mutex<HashMap<String, Slot>>,
    /// Told when one is no longer in use.
    freed: Condvar,
    broken: Mutex<HashMap<String, (Instant, String)>>,
    /// How many changes this process made to each: see `stamp`.
    commits: Mutex<HashMap<String, u64>>,
    /// None: nothing is counted.
    watches: Option<Arc<Watches>>,
}

struct Slot {
    /// Opened by the first who comes, while the others wait for it here and not for each other's workspaces.
    db: Arc<Mutex<Option<Arc<Db>>>>,
    inside: usize,
    used: Instant,
}

/// Keeps a file open while somebody is at work in it.
struct Pin<'a> {
    all: &'a Workspaces,
    id: &'a str,
    db: Arc<Mutex<Option<Arc<Db>>>>,
}

/// When a file was last written to, by anybody: another one than before means that something changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    commits: u64,
    files: [Option<(u64, SystemTime)>; 2],
}

impl Stamp {
    pub fn last_change(&self) -> Option<SystemTime> {
        self.files.iter().flatten().map(|(_, at)| *at).max()
    }

    /// Whether a change that comes now would show. The clock of a file system is not that exact.
    pub fn is_settled(&self) -> bool {
        let old = |(_, at): &(u64, SystemTime)| {
            let age = SystemTime::now().duration_since(*at);
            age.is_ok_and(|age| age > Duration::from_secs(2))
        };
        self.files.iter().flatten().all(old)
    }
}

impl Workspaces {
    pub fn new(folder: PathBuf, undo: PathBuf, limits: Limits) -> Self {
        Self {
            folder,
            undo,
            limits,
            open: Mutex::default(),
            freed: Condvar::new(),
            broken: Mutex::default(),
            commits: Mutex::default(),
            watches: None,
        }
    }

    /// Counts what is done with each file in `watches`, under its own name.
    pub fn watched(mut self, watches: Arc<Watches>) -> Self {
        self.watches = Some(watches);
        self
    }

    /// Refuses an id that is none.
    pub fn path(&self, id: &str) -> Result<PathBuf> {
        let name = super::name_of_workspace(id)?;
        let name = Path::new(&name).file_name().expect("a file");
        Ok(self.folder.join(name))
    }

    /// How many files are open now.
    pub fn open_now(&self) -> usize {
        lock(&self.open).len()
    }

    /// Runs `f` on a snapshot of the file of workspace `id`.
    pub fn read<T>(&self, id: &str, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.inside(id, |db| db.read(f))
    }

    /// Runs `f` in a write transaction of that file. `f` has the only writer there is, and what it reads of the
    /// platform is therefore not older than the last change that was refused or allowed here.
    ///
    /// `check` is asked last, right before the commit: whoever lost their right meanwhile changes nothing.
    pub(crate) fn write<T>(
        &self,
        id: &str,
        f: impl FnOnce(&WriteTx) -> Result<T>,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<T> {
        self.write_with(id, TUNING.patience, false, |tx| {
            let value = f(&tx)?;
            check()?;
            tx.tx.commit()?;
            Ok(value)
        })
    }

    /// `write` for a task of the platform: on the disk before it returns, since the platform forgets it then. It
    /// waits for who is writing now, though not for long.
    pub(crate) fn settle<T>(&self, id: &str, f: impl FnOnce(&WriteTx) -> Result<T>) -> Result<T> {
        self.write_with(id, Some(SETTLING), true, |tx| {
            let value = f(&tx)?;
            tx.tx.commit()?;
            Ok(value)
        })
    }

    fn write_with<T>(
        &self,
        id: &str,
        patience: Option<Duration>,
        durable: bool,
        f: impl FnOnce(WriteTx) -> Result<T>,
    ) -> Result<T> {
        let result = self.inside(id, |db| {
            db.write(patience, durable, |tx| {
                f(WriteTx {
                    tx,
                    recorded: false.into(),
                    changes: Default::default(),
                })
            })
        });
        // Also after a failure, which may have come after the commit.
        *lock(&self.commits).entry(id.to_owned()).or_default() += 1;
        result
    }

    /// Waits until nobody is writing who began before this, in this process or another. For who has just ended somebody's
    /// right to: with what `write` checks, nothing that was allowed before is saved after. A file that is not open here is
    /// opened for this alone, and as it is. One that is stuck is not waited for long, and one that does not open has no writer.
    pub(crate) fn wait_for_writers(&self, id: &str) {
        let until = Instant::now() + SETTLING;
        let db = {
            let open = lock(&self.open);
            open.get(id).map(|slot| slot.db.clone())
        };
        let db = db.and_then(|db| db.try_lock().ok().and_then(|db| db.clone()));
        let waited = match db {
            Some(db) => db.wait_for_writers(until),
            None => self
                .path(id)
                .and_then(|path| Db::new(&path, TUNING).wait_for_writers(until)),
        };
        if let Err(error) = waited {
            tracing::debug!("who writes to workspace {id} was not waited for: {error}");
        }
    }

    fn inside<T>(&self, id: &str, f: impl FnOnce(&Db) -> Result<T>) -> Result<T> {
        let _inside = Inside::enter();
        let pin = self.pin(id)?;
        let result = pin.db().and_then(|db| f(&db));
        result.map_err(|error| self.explain(id, error))
    }

    fn pin<'a>(&'a self, id: &'a str) -> Result<Pin<'a>> {
        if let Some((at, why)) = lock(&self.broken).get(id)
            && at.elapsed() < BROKEN
        {
            let why = anyhow::anyhow!("{why}");
            return Err(Error::WorkspaceUnavailable(why));
        }
        let deadline = Instant::now() + self.limits.patience;
        let mut closing = None;
        let mut open = lock(&self.open);
        loop {
            if let Some(slot) = open.get_mut(id) {
                if slot.inside >= self.limits.inside {
                    return Err(Error::WorkspaceBusy);
                }
                slot.inside += 1;
                break;
            }
            if open.len() >= self.limits.open {
                let unused = open.iter().filter(|(_, slot)| slot.inside == 0);
                let oldest = unused.min_by_key(|(_, slot)| slot.used);
                match oldest.map(|(id, _)| id.clone()) {
                    Some(oldest) => closing = open.remove(&oldest),
                    None => {
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            return Err(Error::WorkspaceBusy);
                        }
                        let waited = self.freed.wait_timeout(open, left);
                        open = waited.unwrap_or_else(PoisonError::into_inner).0;
                        continue;
                    }
                }
            }
            let slot = Slot {
                db: Arc::default(),
                inside: 1,
                used: Instant::now(),
            };
            open.insert(id.to_owned(), slot);
            break;
        }
        let db = open[id].db.clone();
        drop(open);
        // Closing writes to the disk: nobody waits for the lock meanwhile.
        drop(closing);
        Ok(Pin { all: self, id, db })
    }

    /// Opens a file, and brings it to this version's schema.
    fn open(&self, id: &str) -> Result<Db> {
        let path = self.path(id)?;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut connection = Connection::open_with_flags(&path, flags)?;
        configure(&connection)?;
        // One that was copied here may not be in WAL yet.
        let mode: String = connection.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        if mode != "wal" {
            connection.pragma_update(None, "journal_mode", "WAL")?;
        }
        let undo = self.undo.join("workspaces").join(format!("{id}.db"));
        WORKSPACE.apply(&mut connection, Some(&undo))?;
        check_owner(&connection, id)?;
        let watch = self.watches.as_ref();
        let watch = watch.and_then(|watches| watches.file(&format!("workspaces/{id}.db")));
        Ok(Db::new(&path, TUNING).watched(watch))
    }

    /// Makes the file of a new workspace whole before it gets its name. Nothing, if it is there already.
    pub(crate) fn create(
        &self,
        id: &str,
        fill: impl FnOnce(&Transaction) -> Result<()>,
    ) -> Result<()> {
        let path = self.path(id)?;
        os::private_directory(&self.folder).map_err(Error::internal)?;
        if path.exists() {
            return Ok(());
        }
        let partial = self.folder.join(format!("{id}.partial"));
        super::remove(&partial)?;
        let result = build(&partial, id, fill)
            .and_then(|()| std::fs::rename(&partial, &path).map_err(Error::internal))
            .and_then(|()| os::sync_directory(&self.folder).map_err(Error::internal));
        if result.is_err() {
            let _ = super::remove(&partial);
        }
        result
    }

    /// Whether what went wrong is the file's fault, and then for whoever runs the server to see.
    fn explain(&self, id: &str, error: Error) -> Error {
        let Error::Internal(cause) = &error else {
            return error;
        };
        let code = cause
            .downcast_ref::<rusqlite::Error>()
            .and_then(rusqlite::Error::sqlite_error_code);
        match code {
            // Another process is writing, and has been for a while.
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Error::WorkspaceBusy,
            Some(
                ErrorCode::DatabaseCorrupt
                | ErrorCode::NotADatabase
                | ErrorCode::CannotOpen
                | ErrorCode::SystemIoFailure
                | ErrorCode::PermissionDenied,
            ) => {
                tracing::error!("workspace {id}: {cause:#}");
                let Error::Internal(cause) = error else {
                    unreachable!("it was one above");
                };
                Error::WorkspaceUnavailable(cause)
            }
            _ => error,
        }
    }

    /// Closes the files that nobody used for a while.
    pub fn close_idle(&self) {
        self.close_unused(self.limits.idle);
    }

    /// Closes the files that nobody uses now.
    pub fn close_all(&self) {
        self.close_unused(Duration::ZERO);
    }

    fn close_unused(&self, since: Duration) {
        let closing: Vec<Slot> = {
            let mut open = lock(&self.open);
            let idle: Vec<String> = open
                .iter()
                .filter(|(_, slot)| slot.inside == 0 && slot.used.elapsed() >= since)
                .map(|(id, _)| id.clone())
                .collect();
            idle.iter().filter_map(|id| open.remove(id)).collect()
        };
        drop(closing);
    }

    /// Without opening the file. Another process that writes to it shows too, `feedme admin` say.
    pub fn stamp(&self, id: &str) -> Stamp {
        let path = self.path(id).ok();
        let of = |suffix: &str| {
            let mut name = path.as_ref()?.as_os_str().to_owned();
            name.push(suffix);
            let about = std::fs::metadata(name).ok()?;
            // SQLite makes an empty -wal to read, too.
            (about.len() > 0).then_some((about.len(), about.modified().ok()?))
        };
        Stamp {
            commits: lock(&self.commits).get(id).copied().unwrap_or_default(),
            files: [of(""), of("-wal")],
        }
    }
}

impl Pin<'_> {
    fn db(&self) -> Result<Arc<Db>> {
        let mut db = lock(&self.db);
        if let Some(db) = &*db {
            return Ok(db.clone());
        }
        match self.all.open(self.id) {
            Ok(opened) => {
                lock(&self.all.broken).remove(self.id);
                Ok(db.insert(Arc::new(opened)).clone())
            }
            Err(error) => {
                let error = match self.all.explain(self.id, error) {
                    // Whatever it is, a file that does not open is no use to anybody.
                    Error::Internal(cause) => {
                        tracing::error!("workspace {}: {cause:#}", self.id);
                        Error::WorkspaceUnavailable(cause)
                    }
                    other => other,
                };
                if let Error::WorkspaceUnavailable(cause) = &error {
                    let why = (Instant::now(), format!("{cause:#}"));
                    lock(&self.all.broken).insert(self.id.to_owned(), why);
                }
                Err(error)
            }
        }
    }
}

impl Drop for Pin<'_> {
    fn drop(&mut self) {
        let mut open = lock(&self.all.open);
        if let Some(slot) = open.get_mut(self.id) {
            slot.inside -= 1;
            slot.used = Instant::now();
        }
        drop(open);
        self.all.freed.notify_one();
    }
}

fn build(path: &Path, id: &str, fill: impl FnOnce(&Transaction) -> Result<()>) -> Result<()> {
    let mut connection = create(path)?;
    WORKSPACE.apply(&mut connection, None)?;
    let tx = connection.transaction()?;
    tx.execute("INSERT INTO meta (one, workspace_id) VALUES (1, ?1)", [id])?;
    fill(&tx)?;
    tx.commit()?;
    // Closing it puts the -wal in it.
    connection
        .close()
        .map_err(|(_, error)| Error::internal(error))?;
    sync(path)
}

fn check_owner(connection: &Connection, id: &str) -> Result<()> {
    let owner: String =
        connection.query_row("SELECT workspace_id FROM meta", [], |row| row.get(0))?;
    if owner == id {
        return Ok(());
    }
    Err(Error::internal(anyhow::anyhow!(
        "its file is that of the workspace {owner}"
    )))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    use super::*;

    const A: &str = "01970000-0000-7000-8000-00000000000a";
    const B: &str = "01970000-0000-7000-8000-00000000000b";
    const C: &str = "01970000-0000-7000-8000-00000000000c";
    const D: &str = "01970000-0000-7000-8000-00000000000d";
    const E: &str = "01970000-0000-7000-8000-00000000000e";

    fn few(folder: &Path, open: usize) -> Workspaces {
        let limits = Limits {
            open,
            inside: 3,
            patience: Duration::from_millis(100),
            idle: Duration::ZERO,
        };
        let all = Workspaces::new(folder.join("workspaces"), folder.join("undo/1"), limits);
        for id in [A, B, C] {
            all.create(id, |_| Ok(())).unwrap();
        }
        all
    }

    fn touch(all: &Workspaces, id: &str) -> Result<()> {
        all.read(id, |db| {
            Ok(db.query_row("SELECT count(*) FROM cards", [], |_| Ok(()))?)
        })
    }

    #[test]
    fn no_more_files_are_open_than_the_limit_and_the_oldest_makes_room() {
        let folder = tempfile::tempdir().unwrap();
        let all = few(folder.path(), 2);
        for id in [A, B, A, C] {
            touch(&all, id).unwrap();
            assert!(all.open_now() <= 2);
        }
        let open: Vec<String> = lock(&all.open).keys().cloned().collect();
        assert!(!open.contains(&B.to_owned()), "{open:?}");
        all.close_idle();
        assert_eq!(all.open_now(), 0);
        touch(&all, B).unwrap();
    }

    #[test]
    fn whoever_finds_all_in_use_waits_a_little_and_is_told() {
        let folder = tempfile::tempdir().unwrap();
        let all = few(folder.path(), 1);
        let (began, wait) = mpsc::channel();
        let (end, ended) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let (began, ended) = (began, ended);
                all.read(A, |_| {
                    began.send(()).unwrap();
                    ended.recv().unwrap();
                    Ok(())
                })
            });
            wait.recv().unwrap();
            let refused = touch(&all, B);
            assert!(matches!(refused, Err(Error::WorkspaceBusy)), "{refused:?}");
            touch(&all, A).unwrap();
            let waits = scope.spawn(|| touch(&all, B));
            end.send(()).unwrap();
            waits.join().unwrap().unwrap();
        });
    }

    #[test]
    fn a_slow_workspace_takes_only_so_many_threads() {
        let folder = tempfile::tempdir().unwrap();
        let all = few(folder.path(), 3);
        let refused = AtomicUsize::new(0);
        let ((began, wait), (end, ended)) = (mpsc::channel(), mpsc::channel::<()>());
        std::thread::scope(|scope| {
            let all = &all;
            let slow = scope.spawn(move || {
                let hold = |_: &WriteTx| {
                    began.send(()).unwrap();
                    ended.recv().unwrap();
                    Ok(())
                };
                all.write(A, hold, || Ok(()))
            });
            wait.recv().unwrap();
            let others: Vec<_> = (0..7)
                .map(|_| {
                    scope.spawn(|| {
                        if all.write(A, |_| Ok(()), || Ok(())).is_err() {
                            refused.fetch_add(1, Ordering::Relaxed);
                        }
                    })
                })
                .collect();
            // It ends only when all of this was done, so none of it waits for it.
            while !others.iter().all(|other| other.is_finished()) {
                touch(all, B).unwrap();
                assert!(lock(&all.open)[A].inside <= all.limits.inside);
            }
            assert_eq!(refused.load(Ordering::Relaxed), 7);
            end.send(()).unwrap();
            slow.join().unwrap().unwrap();
        });
    }

    #[test]
    fn a_damaged_file_is_refused_and_the_others_go_on() {
        let folder = tempfile::tempdir().unwrap();
        let all = few(folder.path(), 3);
        std::fs::write(all.path(A).unwrap(), b"nothing that SQLite knows, and long enough to be read as something. It is not a database at all, whatever its name says.").unwrap();
        std::fs::copy(all.path(C).unwrap(), all.path(D).unwrap()).unwrap();
        // Damaged; another's; gone.
        for id in [A, D, E] {
            let refused = touch(&all, id);
            assert!(
                matches!(refused, Err(Error::WorkspaceUnavailable(_))),
                "{refused:?}"
            );
            assert!(matches!(
                touch(&all, id),
                Err(Error::WorkspaceUnavailable(_))
            ));
        }
        assert!(!all.path(E).unwrap().exists(), "it was made up");
        touch(&all, B).unwrap();
    }

    #[test]
    fn a_change_that_is_no_longer_allowed_at_its_end_is_undone() {
        let folder = tempfile::tempdir().unwrap();
        let all = few(folder.path(), 3);
        let write = |tx: &WriteTx| {
            let sql = "INSERT INTO board_settings (project_id, card_prefix) VALUES ('a', 'A')";
            Ok(tx.execute(sql, [])?)
        };
        let revoked = all.write(A, write, || Err(Error::Unauthenticated));
        assert!(matches!(revoked, Err(Error::Unauthenticated)));
        let count = |db: &Connection| {
            let sql = "SELECT count(*) FROM board_settings";
            Ok(db.query_row(sql, [], |row| row.get::<_, i64>(0))?)
        };
        assert_eq!(all.read(A, count).unwrap(), 0);
        let before = all.stamp(A);
        all.write(A, write, || Ok(())).unwrap();
        assert_ne!(all.stamp(A), before);
        assert_eq!(all.read(A, count).unwrap(), 1);
    }

    #[test]
    #[should_panic(expected = "two of these could wait for each other")]
    fn nobody_is_in_two_workspaces_at_once() {
        let folder = tempfile::tempdir().unwrap();
        let all = few(folder.path(), 3);
        let _ = all.read(A, |_| touch(&all, B));
    }
}
