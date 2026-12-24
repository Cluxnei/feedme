//! What the server does by itself in the workspaces' files: bring them to this version, log the claims that ran out,
//! delete what was removed long ago. It acts for nobody.
//!
//! There may be a thousand workspaces, so it goes through them one at a time, in one file at once, and looks again only
//! at the ones that were written to since (`Workspaces::stamp`) or whose time has come. A server that stops waits for the
//! one that it is at, and not for the others: every such loop is a `round`.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::attachments::kinds::VERSION as CHECKS;
use super::{query_all, tasks, workspaces};
use crate::db::VersionAtFault;
use crate::db::workspaces::Stamp;
use crate::time::Timestamp;
use crate::{App, Error, Result};

#[derive(Default)]
pub(crate) struct Upkeep {
    seen: Mutex<HashMap<String, Seen>>,
    health: Mutex<Health>,
}

/// What a file had when it was last looked at.
struct Seen {
    /// None: it may have been written to while it was looked at.
    stamp: Option<Stamp>,
    waits: Waits,
}

/// What there is to do in a workspace.
#[derive(Debug, Clone, Copy)]
pub(super) struct Waits {
    /// When the first claim runs out that the log does not tell of.
    claim: Option<Timestamp>,
    /// When the first removed file may be deleted.
    file: Option<Timestamp>,
    /// Whether an attached file was looked at by older checks than there are, and whether one was never seen by an
    /// antivirus.
    pub to_check: bool,
    pub to_scan: bool,
    pub last_event: i64,
    /// Of the file: how large a page is, and how many are empty.
    pub page_size: u64,
    pub free_pages: u64,
}

/// Whether this version can go on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Health {
    /// Nobody asked it to look: this is a command, or a test.
    #[default]
    Unknown,
    Starting,
    Good,
    /// This version fails to migrate one, or most of those used last do not open.
    Bad,
}

/// How many workspaces, the ones used last, have to open before the server says that it is healthy.
const FIRST: usize = 20;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn health(app: &App) -> Health {
    *lock(&app.upkeep().health)
}

/// Says that `start` is about to run, before anybody can ask.
pub fn begin(app: &App) {
    *lock(&app.upkeep().health) = Health::Starting;
}

/// Opens each workspace once, the one used last first, which brings its file to this version. One that does not open
/// stays closed to its people alone. Once the first ones are known, `health` says whether this version is at fault.
pub fn start(app: &App) -> Result<()> {
    let result = open_all(app);
    if result.is_err() {
        *lock(&app.upkeep().health) = Health::Bad;
    }
    result
}

fn open_all(app: &App) -> Result<()> {
    let mut ids: Vec<String> =
        app.platform_read(|db| query_all(db, "SELECT id FROM workspaces", [], |row| row.get(0)))?;
    ids.sort_by_cached_key(|id| Reverse(app.stamp(id).last_change()));
    let (mut opened, mut failed, mut at_fault) = (0, 0, false);
    // A few damaged files are nobody's fault here, and another version would not open them either.
    let judge = |opened: usize, failed: usize, at_fault: bool| {
        let bad = at_fault || failed > opened;
        *lock(&app.upkeep().health) = if bad { Health::Bad } else { Health::Good };
    };
    for (n, id) in round(app, &ids).enumerate() {
        if n == FIRST {
            judge(opened, failed, at_fault);
        }
        match workspaces::finish(app, id).and_then(|()| look(app, id)) {
            Ok(_) => opened += 1,
            // Not its fault, and it opens.
            Err(Error::WorkspaceBusy) => opened += 1,
            Err(error) => {
                failed += 1;
                at_fault |= is_version_s_fault(&error);
                tracing::error!("workspace {id} does not open: {error}");
            }
        }
    }
    if ids.len() <= FIRST {
        judge(opened, failed, at_fault);
    }
    if failed > 0 {
        tracing::error!("{failed} workspaces do not open: `feedme admin status` lists them");
    }
    Ok(())
}

fn is_version_s_fault(error: &Error) -> bool {
    let (Error::Internal(cause) | Error::WorkspaceUnavailable(cause)) = error else {
        return false;
    };
    cause.downcast_ref::<VersionAtFault>().is_some()
}

/// From memory if nobody wrote to the file since.
pub(super) fn look(app: &App, id: &str) -> Result<Waits> {
    // Before reading: what comes in between shows the next time.
    let stamp = app.stamp(id);
    if let Some(seen) = lock(&app.upkeep().seen).get(id)
        && seen.stamp.as_ref() == Some(&stamp)
    {
        return Ok(seen.waits);
    }
    let waits = app.upkeep_read(id, |db| {
        Ok(db.query_row(
            "SELECT (SELECT min(expires_at) FROM card_claims WHERE expiry_logged = 0),
                    (SELECT min(delete_after) FROM unattached_files),
                    EXISTS (SELECT 1 FROM attachments WHERE checked < ?1),
                    EXISTS (SELECT 1 FROM attachments WHERE scan IS NULL OR scan = 'waiting'),
                    (SELECT coalesce(max(id), 0) FROM events),
                    (SELECT page_size FROM pragma_page_size), (SELECT freelist_count FROM pragma_freelist_count)",
            [CHECKS],
            |row| {
                Ok(Waits {
                    claim: row.get(0)?,
                    file: row.get(1)?,
                    to_check: row.get(2)?,
                    to_scan: row.get(3)?,
                    last_event: row.get(4)?,
                    page_size: row.get::<_, i64>(5)?.unsigned_abs(),
                    free_pages: row.get::<_, i64>(6)?.unsigned_abs(),
                })
            },
        )?)
    })?;
    let seen = Seen {
        stamp: stamp.is_settled().then_some(stamp),
        waits,
    };
    lock(&app.upkeep().seen).insert(id.to_owned(), seen);
    Ok(waits)
}

/// What `look` saw the last time, even if the file was written to since.
pub(super) fn last_seen(app: &App, id: &str) -> Option<Waits> {
    lock(&app.upkeep().seen).get(id).map(|seen| seen.waits)
}

pub(super) enum What {
    Claims,
    Files,
}

/// The workspaces where the time of something has come. One that does not open is not among them.
pub(super) fn due(app: &App, what: What) -> Result<Vec<String>> {
    let now = Timestamp::now();
    those(app, |waits| {
        let at = match what {
            What::Claims => waits.claim,
            What::Files => waits.file,
        };
        at.is_some_and(|at| at <= now)
    })
}

/// The workspaces, in order of id, of which this holds. One that does not open is not among them.
pub(super) fn those(app: &App, holds: impl Fn(&Waits) -> bool) -> Result<Vec<String>> {
    let wanted = |id: &String| match look(app, id) {
        Ok(waits) => holds(&waits),
        Err(error) => {
            tracing::debug!("workspace {id} is left out: {error}");
            false
        }
    };
    Ok(round(app, active(app)?).filter(wanted).collect())
}

/// Goes through `all`, of the workspaces, until the server is told to stop. What is left has its turn after the next
/// start, so this is for what the server does by itself, and not for an answer, which would lack some.
pub(super) fn round<T>(app: &App, all: impl IntoIterator<Item = T>) -> impl Iterator<Item = T> {
    all.into_iter().take_while(|_| !app.is_stopping())
}

/// The ids of all workspaces.
pub(super) fn active(app: &App) -> Result<Vec<String>> {
    let sql = "SELECT id FROM workspaces WHERE state = 'active' ORDER BY id";
    app.platform_read(|db| query_all(db, sql, [], |row| row.get(0)))
}

/// Why a file does not open, if that is what an error says: one that is busy does.
pub(super) fn why_closed(error: &Error) -> Option<String> {
    match error {
        Error::Internal(cause) | Error::WorkspaceUnavailable(cause) => Some(format!("{cause:#}")),
        _ => None,
    }
}

/// The slugs of the workspaces that do not open. Each is only looked at if something was written to it since
/// (`look`): `status` checks all that is in them.
pub(super) fn closed(app: &App) -> Result<Vec<String>> {
    let sql = "SELECT id, slug FROM workspaces WHERE state = 'active' ORDER BY slug";
    let all: Vec<(String, String)> =
        app.platform_read(|db| query_all(db, sql, [], |row| Ok((row.get(0)?, row.get(1)?))))?;
    let is_closed = |id: &str| look(app, id).is_err_and(|error| why_closed(&error).is_some());
    let closed = all.into_iter().filter(|(id, _)| is_closed(id));
    Ok(closed.map(|(_, slug)| slug).collect())
}

/// What there is to see to, for whoever runs the server.
#[derive(Debug, serde::Serialize)]
pub struct Status {
    pub workspaces: usize,
    /// The slug of each that does not open, and why.
    pub closed: Vec<(String, String)>,
    pub late: Vec<tasks::Late>,
    /// Files in the folder of the workspaces that are no workspace's.
    pub strangers: Vec<String>,
}

/// Opens every workspace to see whether it does.
pub fn status(app: &App) -> Result<Status> {
    let all: Vec<(String, String)> = app.platform_read(|db| {
        let sql = "SELECT id, slug FROM workspaces ORDER BY slug";
        query_all(db, sql, [], |row| Ok((row.get(0)?, row.get(1)?)))
    })?;
    let mut closed = Vec::new();
    for (id, slug) in &all {
        let sound = app.upkeep_read(id, |db| {
            Ok(db.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0))?)
        });
        let why = match sound {
            Ok(answer) if answer == "ok" => continue,
            Ok(problem) => problem,
            Err(error) => why_closed(&error).unwrap_or_else(|| error.to_string()),
        };
        closed.push((slug.clone(), why));
    }
    let known = |name: &str| all.iter().any(|(id, _)| name.starts_with(id.as_str()));
    let mut strangers: Vec<String> = std::fs::read_dir(app.home().workspaces())
        .map(|files| {
            let names = files.flatten().map(|file| file.file_name());
            let names = names.map(|name| name.to_string_lossy().into_owned());
            names.filter(|name| !known(name)).collect()
        })
        .unwrap_or_default();
    strangers.sort();
    Ok(Status {
        workspaces: all.len(),
        closed,
        late: tasks::late(app)?,
        strangers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_ends_between_two_when_the_server_stops() {
        let folder = tempfile::tempdir().unwrap();
        let app = App::open(crate::Config::new(folder.path().join("a.db"))).unwrap();
        let mut done = Vec::new();
        for n in round(&app, 0..1000) {
            done.push(n);
            if n == 1 {
                app.shut_down();
            }
        }
        assert_eq!(done, [0, 1]);
    }
}
