//! Which folders beside the database are feedme's. A database may be in somebody's home, with a `workspaces` or an `undone`
//! that they made: nothing is deleted there, and nothing is put there, that a file of ours does not say is ours.

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;

use crate::{Error, Result, os};

const MARK: &str = ".feedme-made-this";
/// A folder is ours if the file has this in it, whatever else is called like it.
const SAYS: &str =
    "feedme made this folder, for a conversion, a restore or going back, and may delete it.\n";

/// The start of the text that takes the name of a converted database (`split`).
pub(crate) const NOTE: &str = "This is not a database any more. feedme 2 keeps its data";

fn wrong(what: impl std::fmt::Display) -> Error {
    Error::internal(anyhow::anyhow!("{what}"))
}

pub(crate) fn is_ours(folder: &Path) -> bool {
    let is_folder = fs::symlink_metadata(folder).is_ok_and(|about| about.is_dir());
    is_folder && fs::read_to_string(folder.join(MARK)).is_ok_and(|text| text == SAYS)
}

fn mark(folder: &Path) -> Result<()> {
    drop(os::private_file(&folder.join(MARK), false).map_err(Error::internal)?);
    fs::write(folder.join(MARK), SAYS).map_err(Error::internal)
}

/// Whether nothing is there, or a folder with nothing in it.
fn is_free(folder: &Path) -> Result<bool> {
    match fs::symlink_metadata(folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(true),
        Err(error) => Err(wrong(format_args!("{}: {error}", folder.display()))),
        Ok(about) if about.is_dir() => {
            let mut inside = fs::read_dir(folder)
                .map_err(|error| wrong(format_args!("{}: {error}", folder.display())))?;
            Ok(inside.next().is_none())
        }
        Ok(_) => Ok(false),
    }
}

/// Refuses a place that has something of somebody else's. Changes nothing.
pub(crate) fn check_place(folder: &Path) -> Result<()> {
    if is_ours(folder) || is_free(folder)? {
        return Ok(());
    }
    Err(wrong(format_args!(
        "{} is there, and feedme did not make it: move it somewhere else, or keep feedme's database in a folder of its \
         own. Nothing was changed",
        folder.display()
    )))
}

/// Takes away what `check_place` allows: a folder of ours with all in it, or an empty one.
pub(crate) fn clear_place(folder: &Path) -> Result<()> {
    check_place(folder)?;
    if is_ours(folder) {
        return fs::remove_dir_all(folder).map_err(Error::internal);
    }
    match fs::remove_dir(folder) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(Error::internal(error)),
        _ => Ok(()),
    }
}

/// An empty folder of ours, in the place of an earlier one.
pub(crate) fn make(folder: &Path) -> Result<()> {
    clear_place(folder)?;
    open(folder)
}

/// A folder of ours, which may be there already with something in it.
pub(crate) fn open(folder: &Path) -> Result<()> {
    check_place(folder)?;
    os::private_directory(folder).map_err(Error::internal)?;
    mark(folder)
}

/// It is not on its way any more: from here on nobody deletes it.
pub(crate) fn settle(folder: &Path) -> Result<()> {
    if is_ours(folder) {
        fs::remove_file(folder.join(MARK)).map_err(Error::internal)?;
    }
    Ok(())
}

/// The first of `name`, `name-2`, `name-3`… that is free, or that is ours and `goes_on` with.
pub(crate) fn next_of(
    parent: &Path,
    name: &str,
    goes_on: impl Fn(&Path) -> bool,
) -> Result<std::path::PathBuf> {
    for n in 1.. {
        let folder = match n {
            1 => parent.join(name),
            n => parent.join(format!("{name}-{n}")),
        };
        if is_free(&folder)? || (is_ours(&folder) && goes_on(&folder)) {
            return Ok(folder);
        }
    }
    unreachable!("there is always another number")
}

/// Whether all that is in a folder of workspaces are workspaces' files. A move is all that this is enough for.
pub(crate) fn has_only_workspaces(folder: &Path) -> Result<bool> {
    let inside = match fs::read_dir(folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(true),
        inside => inside.map_err(|error| wrong(format_args!("{}: {error}", folder.display())))?,
    };
    for file in inside {
        let name = file.map_err(Error::internal)?.file_name();
        let name = name.to_string_lossy();
        let id = name.split('.').next().unwrap_or_default();
        if uuid::Uuid::parse_str(id).is_err() && name != MARK {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Refuses to take the name of the database of 1.x from what is neither one, nor the text that took its place.
pub(crate) fn check_name(first: &Path) -> Result<()> {
    let mut start = Vec::new();
    let read =
        fs::File::open(first).and_then(|file| file.take(NOTE.len() as u64).read_to_end(&mut start));
    let free = match read {
        Err(error) if error.kind() == ErrorKind::NotFound => true,
        Err(error) => return Err(wrong(format_args!("{}: {error}", first.display()))),
        Ok(_) => {
            start.is_empty() || start == NOTE.as_bytes() || start.starts_with(b"SQLite format 3\0")
        }
    };
    if free {
        return Ok(());
    }
    Err(wrong(format_args!(
        "{} is no database, and feedme did not write it: move it somewhere else. Nothing was changed",
        first.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_our_own_file_says_is_ours_is_deleted() {
        let parent = tempfile::tempdir().unwrap();
        let folder = parent.path().join("work");
        // Nothing, an empty one, and one of ours.
        for _ in 0..3 {
            make(&folder).unwrap();
            fs::write(folder.join("half done"), "x").unwrap();
        }
        settle(&folder).unwrap();
        for mark in [None, Some("somebody's own")] {
            if let Some(text) = mark {
                fs::write(folder.join(MARK), text).unwrap();
            }
            assert!(
                make(&folder).is_err() && open(&folder).is_err() && clear_place(&folder).is_err()
            );
            assert_eq!(fs::read(folder.join("half done")).unwrap(), b"x");
        }
        fs::remove_dir_all(&folder).unwrap();
        fs::create_dir(&folder).unwrap();
        make(&folder).unwrap();
        // A file with the name.
        fs::remove_dir_all(&folder).unwrap();
        fs::write(&folder, "x").unwrap();
        assert!(clear_place(&folder).is_err() && folder.exists());
        let next = next_of(parent.path(), "work", |_| true).unwrap();
        assert_eq!(next, parent.path().join("work-2"));
    }
}
