//! Which folders beside the database are feedme's. A database may be in somebody's home, with a `workspaces` or an `undone`
//! that they made: nothing is deleted there, and nothing is put there, that a file of ours does not say is ours.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::plain;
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
    is_folder && plain::text(&folder.join(MARK)).is_ok_and(|text| text == SAYS)
}

/// Whether it is a mark that whoever made the folder was stopped while writing: the start of what it says, or nothing.
fn is_cut(mark: &Path) -> bool {
    let is_file = fs::symlink_metadata(mark).is_ok_and(|about| about.is_file());
    is_file && plain::text(mark).is_ok_and(|text| text != SAYS && SAYS.starts_with(&text))
}

/// On the disk before anything else goes into the folder: a cut one beside other files is not ours.
fn mark(folder: &Path) -> Result<()> {
    let mark = folder.join(MARK);
    if mark.exists() {
        if !is_cut(&mark) {
            return Ok(());
        }
        fs::remove_file(&mark).map_err(Error::internal)?;
    }
    plain::write_new(&mark, SAYS.as_bytes()).map_err(Error::internal)?;
    os::sync_directory(folder).map_err(Error::internal)
}

/// Whether nothing is there, or a folder with nothing in it but, at most, a mark that was cut short.
fn is_free(folder: &Path) -> Result<bool> {
    match fs::symlink_metadata(folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(true),
        Err(error) => Err(wrong(format_args!("{}: {error}", folder.display()))),
        Ok(about) if about.is_dir() => {
            let mut inside = fs::read_dir(folder)
                .map_err(|error| wrong(format_args!("{}: {error}", folder.display())))?;
            Ok(match (inside.next(), inside.next()) {
                (None, _) => true,
                (Some(Ok(only)), None) => only.file_name() == MARK && is_cut(&only.path()),
                _ => false,
            })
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

/// What is in a folder, our mark last: whoever is stopped while deleting it finds one that is still ours, or empty.
fn inside(folder: &Path) -> Result<Vec<PathBuf>> {
    let files = match fs::read_dir(folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        files => files.map_err(Error::internal)?,
    };
    let paths = files.map(|file| Ok(file?.path()));
    let mut paths: Vec<PathBuf> = paths
        .collect::<std::io::Result<_>>()
        .map_err(Error::internal)?;
    paths.sort_by_key(|path| path.file_name().is_some_and(|name| name == MARK));
    Ok(paths)
}

/// Takes away what `check_place` allows: a folder of ours with all in it, or an empty one.
pub(crate) fn clear_place(folder: &Path) -> Result<()> {
    check_place(folder)?;
    for path in inside(folder)? {
        let is_folder = fs::symlink_metadata(&path).is_ok_and(|about| about.is_dir());
        let deleted = match is_folder {
            true => fs::remove_dir_all(&path),
            false => fs::remove_file(&path),
        };
        deleted.map_err(Error::internal)?;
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
    let free = match plain::start(first, NOTE.len() as u64) {
        Err(error) if error.kind() == ErrorKind::NotFound => true,
        Err(error) => return Err(wrong(format_args!("{}: {error}", first.display()))),
        Ok(start) => {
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
    fn a_folder_that_is_half_deleted_is_still_ours() {
        let parent = tempfile::tempdir().unwrap();
        let folder = parent.path().join("work");
        make(&folder).unwrap();
        for name in ["-", ".a", "copy.db", "z"] {
            fs::write(folder.join(name), "x").unwrap();
        }
        let files = inside(&folder).unwrap();
        assert_eq!(files.len(), 5);
        for file in files {
            check_place(&folder).unwrap();
            fs::remove_file(file).unwrap();
        }
        make(&folder).unwrap();
        assert!(is_ours(&folder));
    }

    #[test]
    fn a_mark_that_was_cut_short_alone_in_its_folder_is_finished() {
        let parent = tempfile::tempdir().unwrap();
        let folder = parent.path().join("work");
        let cut_short = |text: &str| {
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join(MARK), text).unwrap();
        };
        for text in ["", "feedme made th", &SAYS[..SAYS.len() - 1]] {
            for take in [make, open] {
                cut_short(text);
                assert!(!is_ours(&folder));
                take(&folder).unwrap();
                assert!(is_ours(&folder), "{text:?}");
            }
            cut_short(text);
            clear_place(&folder).unwrap();
            assert!(!folder.exists());
        }

        let refused = || {
            assert!(
                make(&folder).is_err() && open(&folder).is_err() && clear_place(&folder).is_err()
            );
        };
        cut_short("feedme made th");
        fs::write(folder.join("theirs"), "x").unwrap();
        refused();
        assert_eq!(fs::read(folder.join("theirs")).unwrap(), b"x");
        assert_eq!(fs::read(folder.join(MARK)).unwrap(), b"feedme made th");
        for text in ["somebody's own", &format!("{SAYS}and more")] {
            cut_short(text);
            refused();
            assert_eq!(fs::read_to_string(folder.join(MARK)).unwrap(), text);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_place_of_the_mark_is_refused() {
        let parent = tempfile::tempdir().unwrap();
        let folder = parent.path().join("work");
        let theirs = parent.path().join("theirs");
        fs::write(&theirs, "").unwrap();
        fs::create_dir(&folder).unwrap();
        std::os::unix::fs::symlink(&theirs, folder.join(MARK)).unwrap();
        assert!(make(&folder).is_err() && open(&folder).is_err() && clear_place(&folder).is_err());
        assert!(folder.join(MARK).is_symlink() && theirs.exists());
    }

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
