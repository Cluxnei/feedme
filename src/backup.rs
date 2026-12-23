//! A copy of an instance's databases while it runs: `platform.db` first, and then the file of each workspace that it
//! lists. In that order, since everything that spans both is decided in the platform and repeated in the workspaces: a
//! workspace that is some seconds newer than its platform is asked again for what it did already, and knows it did.
//!
//! The copy is a folder that feedme opens as it is. The attached files are not in it.
//!
//! `restore` puts one in the place of what there is, which it moves out of the way and never deletes. That there is a
//! `platform.db` is what decides here too, and it is the last to come: killed before, no server starts on a half of it,
//! and running it again goes on.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db::{
    Home, PLATFORM, RESTORING as SCRATCH, WORKSPACE, copy, name_of_workspace, ours, plain,
};
use crate::service::query_all;
use crate::split::tables::{Index, check_known, check_sound};
use crate::split::{hold, is_database, size_of};
use crate::time::Timestamp;
use crate::{App, Error, Result, os};

pub const MANIFEST: &str = "manifest.json";

/// What is in a backup, written last: a folder without one was cut short.
#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    /// Of the feedme that made it.
    pub version: String,
    /// In milliseconds since 1970.
    pub made_at: i64,
    pub files: Vec<Copied>,
    /// The workspaces that could not be copied, and why. The others were.
    pub failed: Vec<Failed>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Copied {
    /// `platform.db`, or `workspaces/<id>.db`.
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Failed {
    pub workspace: String,
    pub why: String,
}

fn wrong(what: impl std::fmt::Display) -> Error {
    Error::internal(anyhow::anyhow!("{what}"))
}

/// Copies all of the databases to a new folder, and checks each copy.
pub fn make(app: &App, to: &Path) -> Result<Manifest> {
    if to.exists() {
        return Err(wrong(format_args!("{} is there already", to.display())));
    }
    let target = Home::new(&to.join("feedme.db"));
    os::private_directory(&target.workspaces()).map_err(Error::internal)?;
    app.platform_read(|db| copy(db, &target.platform()))?;
    let platform = open(&target.platform())?;
    check_sound(&platform, "the copy of platform.db", Index::None)?;
    // What the copy lists, not what there is by now.
    let ids: Vec<String> = query_all(
        &platform,
        "SELECT id FROM workspaces WHERE state = 'active' ORDER BY id",
        [],
        |row| row.get(0),
    )?;
    drop(platform);

    let mut files = vec![described(to, "platform.db")?];
    let mut failed = Vec::new();
    for id in ids {
        let name = name_of_workspace(&id)?;
        let path = to.join(&name);
        let copied = app
            .upkeep_read(&id, |db| copy(db, &path))
            .and_then(|()| check_sound(&open(&path)?, "the copy", Index::None))
            .and_then(|()| described(to, &name));
        match copied {
            Ok(copied) => files.push(copied),
            Err(error) => {
                let _ = crate::db::remove(&path);
                let why = match error {
                    Error::Internal(cause) | Error::WorkspaceUnavailable(cause) => {
                        format!("{cause:#}")
                    }
                    other => other.to_string(),
                };
                failed.push(Failed { workspace: id, why });
            }
        }
    }
    let manifest = Manifest {
        version: env!("CARGO_PKG_VERSION").into(),
        made_at: Timestamp::now().0,
        files,
        failed,
    };
    let path = to.join(MANIFEST);
    let text = serde_json::to_string_pretty(&manifest).map_err(Error::internal)?;
    plain::write_new(&path, text.as_bytes()).map_err(Error::internal)?;
    os::sync_directory(to).map_err(Error::internal)?;
    Ok(manifest)
}

/// What a restore put in place.
#[derive(Debug)]
pub struct Restored {
    pub databases: usize,
    /// Where what was there before is now, if there was anything.
    pub replaced: Option<PathBuf>,
}

/// Puts a backup in the place of the databases of an instance that nobody has open: a folder that `make` made, or one
/// file, a database of 1.x, which is then converted at the next start.
pub fn restore(home: &Home, from: &Path) -> Result<Restored> {
    home.alone(|| restore_in_steps(home, from, &mut |_| Ok(())))
}

fn restore_in_steps(
    home: &Home,
    from: &Path,
    steps: &mut dyn FnMut(&str) -> Result<()>,
) -> Result<Restored> {
    let whole = from.is_dir();
    let files = if whole {
        check_whole(from)?
    } else {
        if !is_database(from)? {
            return Err(wrong(format_args!(
                "{} is neither a folder that `feedme admin backup` made nor a database of feedme 1",
                from.display()
            )));
        }
        let first = open(from)?;
        check_known(&first)?;
        check_sound(&first, "the backup", Index::None)?;
        Vec::new()
    };
    let scratch = home.join(SCRATCH);
    ours::check_place(&scratch)?;
    ours::check_name(&home.first)?;
    // Without a platform.db beside it, it may be somebody's own. If not, it is what is left of an instance.
    let workspaces = home.workspaces();
    if !home.platform().exists() && !ours::has_only_workspaces(&workspaces)? {
        ours::check_place(&workspaces)?;
    }
    let needed = size_of(from);
    let free = os::free_space(&home.folder()).map_err(Error::internal)?;
    if free + size_of(&scratch) < needed {
        let mb = |bytes: u64| bytes.div_ceil(1024 * 1024);
        return Err(wrong(format_args!(
            "restoring needs {} MB free in {}, and there are {}. Nothing was changed",
            mb(needed),
            home.folder().display(),
            free / (1024 * 1024)
        )));
    }

    // On this volume first, where what is left is to give it its name.
    ours::make(&scratch)?;
    os::private_directory(&scratch.join("workspaces")).map_err(Error::internal)?;
    let put = |from: &Path, name: &str| -> Result<()> {
        plain::copy_new(from, &scratch.join(name)).map_err(Error::internal)
    };
    for file in &files {
        put(&from.join(&file.name), &file.name)?;
        if described(&scratch, &file.name)?.sha256 != file.sha256 {
            return Err(wrong(format_args!(
                "{} is not as the backup has it. Nothing was changed",
                file.name
            )));
        }
    }
    if !whole {
        put(from, "first.db")?;
    }
    os::sync_directory(&scratch.join("workspaces")).map_err(Error::internal)?;
    steps("the backup is copied")?;

    // A server has it open for as long as it runs.
    if home.platform().exists() {
        drop(hold(&home.platform())?);
    }
    if is_database(&home.first)? {
        drop(hold(&home.first)?);
    }
    let replaced = replaced_folder(home)?;
    let moved = |from: PathBuf, to: PathBuf| -> Result<()> {
        if from.exists() {
            ours::open(&replaced)?;
            fs::rename(from, to).map_err(Error::internal)?;
        }
        Ok(())
    };
    moved(home.platform(), replaced.join("platform.db"))?;
    steps("platform.db is out of the way")?;
    moved(home.workspaces(), replaced.join("workspaces"))?;
    if is_database(&home.first)? {
        moved(home.first.clone(), replaced.join("feedme.db"))?;
    }
    steps("the workspaces are out of the way")?;
    if whole {
        fs::rename(scratch.join("workspaces"), home.workspaces()).map_err(Error::internal)?;
        os::sync_directory(&home.folder()).map_err(Error::internal)?;
        steps("the workspaces are in place")?;
        fs::rename(scratch.join("platform.db"), home.platform()).map_err(Error::internal)?;
    } else {
        fs::rename(scratch.join("first.db"), &home.first).map_err(Error::internal)?;
    }
    os::sync_directory(&home.folder()).map_err(Error::internal)?;
    steps("it is in place")?;
    let _ = ours::clear_place(&scratch);
    Ok(Restored {
        databases: files.len().max(1),
        replaced: ours::is_ours(&replaced).then_some(replaced),
    })
}

/// Reads a backup's list, and refuses one that is not whole or that this version does not know.
fn check_whole(from: &Path) -> Result<Vec<Copied>> {
    let list = plain::text(&from.join(MANIFEST)).map_err(|error| {
        wrong(format_args!(
            "{} has no {MANIFEST}, so it is no backup, or one that was cut short: {error}",
            from.display()
        ))
    })?;
    let manifest: Manifest = serde_json::from_str(&list).map_err(Error::internal)?;
    let mut platform = false;
    for file in &manifest.files {
        // Written by us, and still a file that somebody may have changed: it names nothing outside the folder.
        let id = file.name.strip_prefix("workspaces/");
        let id = id.and_then(|name| name.strip_suffix(".db"));
        let known = match id {
            Some(id) => name_of_workspace(id).is_ok(),
            None => file.name == "platform.db",
        };
        if !known {
            return Err(wrong(format_args!(
                "the backup lists a file that is none of feedme's: {}",
                file.name
            )));
        }
        platform |= id.is_none();
        let database = open(&from.join(&file.name))?;
        let has: i64 = database.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let schema = if id.is_none() { &PLATFORM } else { &WORKSPACE };
        if has < 1 || has as usize > schema.migrations.len() {
            return Err(wrong(format_args!(
                "the backup is from feedme {}, later than this one: install that version first. Nothing was changed",
                manifest.version
            )));
        }
    }
    if !platform {
        return Err(wrong("the backup has no platform.db"));
    }
    // Each that it says there is, but those that it says could not be copied.
    let sql = "SELECT id FROM workspaces WHERE state = 'active'";
    let active: Vec<String> =
        query_all(&open(&from.join("platform.db"))?, sql, [], |row| row.get(0))?;
    for id in active {
        let name = name_of_workspace(&id)?;
        let failed = manifest.failed.iter().any(|failed| failed.workspace == id);
        if !failed && !manifest.files.iter().any(|file| file.name == name) {
            return Err(wrong(format_args!(
                "the backup is not whole: it lacks {name}"
            )));
        }
    }
    Ok(manifest.files)
}

/// Where what is there goes: a new folder, or the one of a restore that was cut short in between.
fn replaced_folder(home: &Home) -> Result<PathBuf> {
    ours::next_of(&home.folder(), "replaced", |folder| {
        let cut_short = folder.join("platform.db").exists() && !folder.join("workspaces").exists();
        !home.platform().exists() && cut_short
    })
}

fn open(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Ok(Connection::open_with_flags(path, flags)?)
}

fn described(folder: &Path, name: &str) -> Result<Copied> {
    let mut hash = Hashing(Sha256::new());
    let bytes = plain::read_into(&folder.join(name), &mut hash).map_err(Error::internal)?;
    let sha256 = hash.0.finalize();
    Ok(Copied {
        name: name.into(),
        bytes,
        sha256: sha256.iter().map(|byte| format!("{byte:02x}")).collect(),
    })
}

struct Hashing(Sha256);

impl std::io::Write for Hashing {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{Actor, workspaces};
    use crate::{Config, Language};

    fn slugs(home: &Home) -> Vec<String> {
        let app = App::open(Config::new(&home.first)).unwrap();
        let list = workspaces::list(&app, &Actor::System, &Default::default()).unwrap();
        let slugs = list.items.into_iter().map(|workspace| {
            // Its file is there, and is its own.
            app.read(
                &Actor::System,
                &workspace.slug,
                crate::service::Role::Viewer,
                |_, _| Ok(()),
            )
            .unwrap();
            workspace.slug
        });
        slugs.collect()
    }

    fn add(home: &Home, slug: &str) {
        let app = App::open(Config::new(&home.first)).unwrap();
        workspaces::create(&app, &Actor::System, slug, slug, Language::English).unwrap();
    }

    #[test]
    fn a_restore_killed_after_any_step_is_ended_by_the_next() {
        let folder = tempfile::tempdir().unwrap();
        let mut stops = 0;
        loop {
            let place = folder.path().join(format!("{stops}/feedme.db"));
            fs::create_dir(place.parent().unwrap()).unwrap();
            let home = Home::new(&place);
            add(&home, "casa");
            let backup = home.join("backup");
            make(&App::open(Config::new(&home.first)).unwrap(), &backup).unwrap();
            add(&home, "loja");
            let mut at = 0;
            let killed = restore_in_steps(&home, &backup, &mut |_| {
                at += 1;
                if at > stops {
                    return Err(wrong("killed"));
                }
                Ok(())
            });
            if killed.is_ok() {
                break;
            }
            // Whatever starts is one or the other, whole.
            if home.platform().exists() {
                let there = slugs(&home);
                assert!(there == ["casa", "loja"] || there == ["casa"], "{there:?}");
            } else {
                assert!(home.open_platform().is_err(), "{stops}: a new instance");
            }
            restore(&home, &backup).unwrap();
            assert_eq!(slugs(&home), ["casa"]);
            let replaced = Home::new(&home.join("replaced/feedme.db"));
            assert_eq!(slugs(&replaced), ["casa", "loja"], "after {stops}");
            stops += 1;
        }
        assert!(stops >= 5, "only {stops} steps");
    }

    #[test]
    fn a_restore_leaves_what_is_somebody_else_s() {
        let folder = tempfile::tempdir().unwrap();
        let from = Home::new(&folder.path().join("from/feedme.db"));
        fs::create_dir(folder.path().join("from")).unwrap();
        add(&from, "casa");
        let backup = folder.path().join("backup");
        make(&App::open(Config::new(&from.first)).unwrap(), &backup).unwrap();
        for name in ["workspaces", SCRATCH, "feedme.db", "replaced"] {
            let place = folder.path().join(format!("in-{name}"));
            fs::create_dir(&place).unwrap();
            let home = Home::new(&place.join("feedme.db"));
            let own = if name == "feedme.db" {
                place.join(name)
            } else {
                fs::create_dir(place.join(name)).unwrap();
                place.join(name).join("thesis.txt")
            };
            fs::write(&own, "years of work").unwrap();
            let restored = restore(&home, &backup);
            assert_eq!(fs::read(&own).unwrap(), b"years of work", "{name}");
            if name == "replaced" {
                // Another folder takes what was there.
                restored.unwrap();
                let again = restore(&home, &backup).unwrap();
                assert_eq!(again.replaced, Some(place.join("replaced-2")));
                assert_eq!(slugs(&home), ["casa"]);
            } else {
                assert!(
                    format!("{:?}", restored.unwrap_err()).contains("move it"),
                    "{name}"
                );
                assert!(!home.platform().exists());
            }
        }
    }

    #[test]
    fn what_is_no_whole_backup_or_is_in_use_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(&folder.path().join("feedme.db"));
        add(&home, "casa");
        let backup = home.join("backup");
        let app = App::open(Config::new(&home.first)).unwrap();
        make(&app, &backup).unwrap();
        let refused = |why: &str| {
            let error = format!("{:?}", restore(&home, &backup).unwrap_err());
            assert!(error.contains(why), "{error}");
            assert!(!home.join("replaced").exists());
        };
        // A server that does nothing now.
        app.platform_read(|_| Ok(())).unwrap();
        refused("open in another process");
        drop(app);
        let list = fs::read_to_string(backup.join(MANIFEST)).unwrap();
        for (change, why) in [
            (list.replace("workspaces/", "../"), "none of feedme's"),
            (
                list.replace("\"sha256\": \"", "\"sha256\": \"0"),
                "not as the backup has it",
            ),
        ] {
            fs::write(backup.join(MANIFEST), change).unwrap();
            refused(why);
        }
        fs::remove_file(backup.join(MANIFEST)).unwrap();
        refused("cut short");
    }
}
