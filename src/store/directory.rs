//! Objects as files: `<root>/<workspace>/<attachment>`.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{Object, Result, Store, StoreError, check_key};
use crate::time::Timestamp;

/// How the name of a file that is still being written starts. No key starts so.
const PARTIAL: &str = ".partial-";

pub struct Directory {
    root: PathBuf,
}

impl From<std::io::Error> for StoreError {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            ErrorKind::NotFound => Self::Missing,
            _ => Self::failed(error),
        }
    }
}

impl Directory {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn path(&self, key: &str) -> Result<PathBuf> {
        check_key(key)?;
        Ok(self.root.join(key))
    }
}

impl Store for Directory {
    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        let path = self.path(key)?;
        let parent = path.parent().expect("a key is under the root");
        // Only for us, as the database is.
        let mut directories = DirBuilder::new();
        let made = directories.recursive(true).mode(0o700).create(parent);
        made.map_err(StoreError::failed)?;
        let partial = parent.join(format!("{PARTIAL}{}", crate::service::new_id()));
        let written = (|| {
            let mut options = OpenOptions::new();
            let mut file = options
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&partial)?;
            file.write_all(bytes)?;
            // On the disk before the database says that it is there, whatever happens to the power.
            file.sync_all()?;
            fs::rename(&partial, &path)?;
            File::open(parent)?.sync_all()
        })();
        if written.is_err() {
            let _ = fs::remove_file(&partial);
        }
        // Never "missing", which would be about the object.
        written.map_err(StoreError::failed)
    }

    fn get(&self, key: &str, range: Option<(u64, u64)>) -> Result<Vec<u8>> {
        let mut file = File::open(self.path(key)?)?;
        let Some((first, last)) = range else {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            return Ok(bytes);
        };
        file.seek(SeekFrom::Start(first))?;
        let mut bytes = vec![0; (last - first + 1) as usize];
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn delete(&self, key: &str) -> Result<()> {
        match fs::remove_file(self.path(key)?) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    fn exists(&self, key: &str) -> Result<bool> {
        Ok(self.path(key)?.try_exists()?)
    }

    fn list(&self, prefix: &str) -> Result<Vec<Object>> {
        let entries = match fs::read_dir(self.path(prefix)?) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut objects = Vec::new();
        for entry in entries {
            let entry = entry?;
            let about = match entry.metadata() {
                Ok(about) => about,
                // Deleted meanwhile.
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            let modified = about.modified()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(PARTIAL) {
                // Left by a crash. None takes a day to write.
                let age = SystemTime::now()
                    .duration_since(modified)
                    .unwrap_or_default();
                if age > Duration::from_secs(24 * 60 * 60) {
                    fs::remove_file(entry.path())?;
                }
                continue;
            }
            let since = modified.duration_since(UNIX_EPOCH).unwrap_or_default();
            if about.is_file() {
                objects.push(Object {
                    key: format!("{prefix}/{name}"),
                    size: about.len(),
                    modified: Timestamp(since.as_millis() as i64),
                });
            }
        }
        Ok(objects)
    }
}
