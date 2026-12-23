//! The only place where a database's file is opened without SQLite: to know what it is, to copy it, to have it on the disk.
//!
//! On Unix, SQLite's locks belong to the process, and closing a file lets go of all that the process has on it,
//! whichever part of it opened it. Whoever has a database open says so here (`Held`), and it is then refused to open it
//! in any other way. `tests/files.rs` fails if something else in the source opens files.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Error, Read, Result, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::os;

static HELD: Mutex<Option<HashMap<PathBuf, usize>>> = Mutex::new(None);

fn held() -> MutexGuard<'static, Option<HashMap<PathBuf, usize>>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// By whatever way it is named.
fn known_as(path: &Path) -> PathBuf {
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty());
    let folder = folder.unwrap_or(Path::new("."));
    let folder = folder.canonicalize().unwrap_or_else(|_| folder.to_owned());
    folder.join(path.file_name().unwrap_or_default())
}

/// Says that SQLite has this database open in this process, for as long as it is kept.
#[derive(Debug)]
pub(crate) struct Held(PathBuf);

impl Held {
    pub fn new(path: &Path) -> Self {
        let path = known_as(path);
        let mut held = held();
        *held
            .get_or_insert_default()
            .entry(path.clone())
            .or_default() += 1;
        Self(path)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(held) = held().as_mut()
            && let Some(times) = held.get_mut(&self.0)
        {
            *times -= 1;
            if *times == 0 {
                held.remove(&self.0);
            }
        }
    }
}

/// `-shm` has locks of its own, and stands or falls with its database.
fn check(path: &Path) -> Result<()> {
    let name = path.to_string_lossy();
    let database = name.strip_suffix("-shm").map_or(path, Path::new);
    let held = held();
    if held
        .as_ref()
        .is_some_and(|held| held.contains_key(&known_as(database)))
    {
        return Err(Error::other(format!(
            "{name} is open here, and only SQLite may open it again"
        )));
    }
    Ok(())
}

fn open(path: &Path) -> Result<File> {
    check(path)?;
    File::open(path)
}

/// What it begins with: `most` bytes, or all there is.
pub(crate) fn start(path: &Path, most: u64) -> Result<Vec<u8>> {
    let mut start = Vec::new();
    open(path)?.take(most).read_to_end(&mut start)?;
    Ok(start)
}

/// Reads all of it into `to`, and returns how much it was.
pub(crate) fn read_into(path: &Path, to: &mut impl Write) -> Result<u64> {
    std::io::copy(&mut open(path)?, to)
}

/// A new file for its owner alone, with this in it and on the disk.
pub(crate) fn write_new(path: &Path, content: &[u8]) -> Result<()> {
    let mut file = os::private_file(path, true)?;
    file.write_all(content)?;
    file.sync_all()
}

/// The same with what is in another.
pub(crate) fn copy_new(from: &Path, to: &Path) -> Result<()> {
    let mut source = open(from)?;
    let mut target = os::private_file(to, true)?;
    std::io::copy(&mut source, &mut target)?;
    target.sync_all()
}

/// Puts what was written to a file on the disk.
pub(crate) fn sync(path: &Path) -> Result<()> {
    check(path)?;
    OpenOptions::new().write(true).open(path)?.sync_all()
}

/// The first bytes of a write-ahead log, which has no locks.
pub(crate) fn log_start<const N: usize>(database: &Path) -> Option<[u8; N]> {
    let mut log = database.as_os_str().to_owned();
    log.push("-wal");
    let mut start = [0; N];
    File::open(log).ok()?.read_exact(&mut start).ok()?;
    Some(start)
}

/// Waits until no other process has this file locked, and locks it for as long as it is kept.
pub(crate) fn lock(path: &Path) -> Result<File> {
    let file = os::private_file(path, false)?;
    match file.lock() {
        // Of a file system that has none, there is nothing better to do than go on.
        Err(error) if error.kind() != std::io::ErrorKind::Unsupported => Err(error),
        _ => Ok(file),
    }
}

/// Whether `path` is a text, and which.
pub(crate) fn text(path: &Path) -> Result<String> {
    check(path)?;
    fs::read_to_string(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_sqlite_has_open_is_opened_by_nobody_else() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.db");
        write_new(&path, b"SQLite format 3").unwrap();
        assert_eq!(start(&path, 6).unwrap(), b"SQLite");
        let (one, other) = (
            Held::new(&path),
            Held::new(&folder.path().join(".").join("a.db")),
        );
        drop(one);
        let shm = folder.path().join("a.db-shm");
        assert!(start(&path, 6).is_err() && sync(&path).is_err() && text(&path).is_err());
        assert!(
            start(&shm, 6)
                .unwrap_err()
                .to_string()
                .contains("only SQLite")
        );
        assert!(copy_new(&path, &folder.path().join("b.db")).is_err());
        assert!(!folder.path().join("b.db").exists());
        drop(other);
        sync(&path).unwrap();
    }
}
