//! Looking at the files that are here already: with checks that are newer than they are, and with the
//! antivirus, if it never saw them. Little by little, one at a time in memory, and for nobody, as `cleaning`.
//! It marks them, and keeps them.

use rusqlite::{Connection, OptionalExtension};
use serde_json::json;

use super::kinds::{self, Examined};
use super::records::{self, Find};
use super::scanner::Verdict;
use super::{codes, content, key, store_error};
use crate::db::WriteTx;
use crate::service::upkeep;
use crate::store::StoreError;
use crate::time::Timestamp;
use crate::{App, Result};

/// Where it is in the list of files, so that one that cannot be read does not hold the others up.
#[derive(Debug, Default)]
pub struct Checking {
    /// A workspace, and a file in it.
    workspace: String,
    last: String,
}

struct Waiting {
    id: String,
    name: String,
    kind: String,
    shown: bool,
    sha256: String,
    size: i64,
    to_check: bool,
    to_scan: bool,
}

fn next(connection: &Connection, after: &str, scan: bool) -> Result<Option<Waiting>> {
    // Two queries, each with its own index: one with OR would read every file.
    const FROM: &str = "SELECT id, name, type, width IS NOT NULL, sha256, size, checked < ?2,
               ?3 AND (scan IS NULL OR scan = 'waiting')
        FROM attachments WHERE id > ?1";
    let read = |row: &rusqlite::Row| {
        Ok(Waiting {
            id: row.get(0)?,
            name: row.get(1)?,
            kind: row.get(2)?,
            shown: row.get(3)?,
            sha256: row.get(4)?,
            size: row.get(5)?,
            to_check: row.get(6)?,
            to_scan: row.get(7)?,
        })
    };
    let one = |sql: String| {
        connection
            .query_row(&sql, (after, kinds::VERSION, scan), read)
            .optional()
    };
    // Of any older version, each of which has its place in the index.
    let mut found = None;
    for version in 0..kinds::VERSION {
        let old = one(format!(
            "{FROM} AND checked = {version} ORDER BY id LIMIT 1"
        ))?;
        found = [found, old].into_iter().flatten().min_by(by_id);
    }
    if scan {
        let unseen = one(format!(
            "{FROM} AND (scan IS NULL OR scan = 'waiting') ORDER BY id LIMIT 1"
        ))?;
        found = [found, unseen].into_iter().flatten().min_by(by_id);
    }
    Ok(found)
}

fn by_id(a: &Waiting, b: &Waiting) -> std::cmp::Ordering {
    a.id.cmp(&b.id)
}

/// Looks at the next file that needs it, one workspace after the other. False if there was none until the end of the
/// list, where it begins again. What cannot be read now is looked at in the next round.
pub fn check_next(app: &App, place: &mut Checking) -> Result<bool> {
    let scanner = app.scanner();
    // While it does not answer, only the checks that need none go on.
    let scan = scanner.is_some_and(|scanner| scanner.down_since().is_none());
    let waiting = upkeep::those(app, |waits| waits.to_check || scan && waits.to_scan)?;
    let mut found = None;
    for workspace in upkeep::round(app, waiting) {
        if workspace < place.workspace {
            continue;
        }
        if workspace > place.workspace {
            place.last.clear();
            place.workspace.clone_from(&workspace);
        }
        let next = app.upkeep_read(&workspace, |connection| next(connection, &place.last, scan));
        match next {
            Ok(None) => {}
            Ok(Some(file)) => {
                found = Some((workspace, file));
                break;
            }
            // It keeps no other from being looked at.
            Err(error) => tracing::warn!("the files of workspace {workspace} wait: {error}"),
        }
    }
    let Some((workspace, file)) = found else {
        *place = Checking::default();
        return Ok(false);
    };
    place.last.clone_from(&file.id);
    let bytes = match app.store().get(&key(&workspace, &file.id), None) {
        Ok(bytes) => bytes,
        // A database older than what is kept of the removed files. There is nothing to look at.
        Err(StoreError::Missing) => return Ok(true),
        Err(error) => return Err(store_error(error)),
    };
    if file.to_check {
        let examined = look_again(&file.name, &file.kind, file.shown, &bytes);
        app.upkeep_write(&workspace, |tx| keep(tx, &file.id, &examined))?;
    }
    if let Some(scanner) = scanner.filter(|_| file.to_scan) {
        let verdict = match scanner.scan(&bytes) {
            Ok(verdict) => verdict,
            // It is noted.
            Err(_) => return Ok(true),
        };
        let state = match &verdict {
            Verdict::Clean => "clean",
            Verdict::Infected(_) => "infected",
        };
        if let Verdict::Infected(signature) = &verdict {
            let author = app.upkeep_read(&workspace, |connection| {
                let sql = "SELECT author_kind, author_id FROM attachments WHERE id = ?1";
                let author = connection.query_row(sql, [&file.id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                });
                Ok(author.optional()?)
            })?;
            // It may be removed by now.
            let Some((author_kind, author_id)) = author else {
                return Ok(true);
            };
            let find = Find {
                workspace_id: &workspace,
                attachment_id: Some(&file.id),
                author_kind: &author_kind,
                author_id: &author_id,
                kind: &file.kind,
                size: file.size,
                sha256: &file.sha256,
                signature,
            };
            // Before the file says so: if the server stops in between, it is found again, and told of once.
            app.platform_write(|tx| records::found(tx, &find))?;
        }
        app.upkeep_write(&workspace, |tx| {
            let sql = "UPDATE attachments SET scan = ?2 WHERE id = ?1";
            tx.execute(sql, (&file.id, state))?;
            Ok(())
        })?;
    }
    Ok(true)
}

/// What `kinds` says of a file that is here. The type of an image that is shown stays what it is.
pub(super) fn look_again(name: &str, kind: &str, shown: bool, bytes: &[u8]) -> Examined {
    let shown = shown.then(|| content::shown_type(kind)).flatten();
    content::examine(name, bytes, shown)
}

/// Keeps what was found, in a file that may be removed by now. Nothing tells of it: nobody did anything.
pub(super) fn keep(tx: &WriteTx, id: &str, examined: &Examined) -> Result<()> {
    tx.execute(
        "UPDATE attachments SET type = ?2, marks = ?3, checked = ?4 WHERE id = ?1",
        (
            id,
            examined.kind,
            json!(codes(&examined.found)).to_string(),
            kinds::VERSION,
        ),
    )?;
    Ok(())
}

/// Drops the counts and the finds of long ago, and frees what waits for an antivirus that the instance has no more.
/// When the server starts, and once a day.
pub fn tidy(app: &App) -> Result<()> {
    let day = 24 * 60 * 60;
    let before = Timestamp::now().plus_seconds(-records::KEPT_DAYS * day);
    app.platform_write(|tx| {
        tx.execute(
            "DELETE FROM file_refusals WHERE day < ?1",
            [records::day(before)],
        )?;
        tx.execute("DELETE FROM infected_files WHERE created_at < ?1", [before])?;
        Ok(())
    })?;
    if app.scanner().is_some() {
        return Ok(());
    }
    // `to_scan` is of those that no antivirus ever saw, too: only the ones that wait are written to.
    for workspace in upkeep::round(app, upkeep::those(app, |waits| waits.to_scan)?) {
        let freed = app.upkeep_read(&workspace, |connection| {
            let sql = "SELECT EXISTS (SELECT 1 FROM attachments WHERE scan = 'waiting')";
            Ok(connection.query_row(sql, [], |row| row.get::<_, bool>(0))?)
        });
        let freed = freed.and_then(|waiting| match waiting {
            false => Ok(()),
            true => app.upkeep_write(&workspace, |tx| {
                tx.execute(
                    "UPDATE attachments SET scan = NULL WHERE scan = 'waiting'",
                    [],
                )?;
                Ok(())
            }),
        });
        if let Err(error) = freed {
            tracing::warn!("the files of workspace {workspace} still wait: {error}");
        }
    }
    Ok(())
}
