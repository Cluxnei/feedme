//! Looking at the files that are here already: with checks that are newer than they are, and with the
//! antivirus, if it never saw them. Little by little, one at a time in memory, and for nobody, as `cleaning`.
//! It marks them, and keeps them.

use rusqlite::{Connection, OptionalExtension};
use serde_json::json;

use super::kinds::{self, Examined};
use super::records::{self, Find};
use super::scanner::Verdict;
use super::{codes, content, key, store_error};
use crate::store::StoreError;
use crate::time::Timestamp;
use crate::{App, Result};

/// Where it is in the list of files, so that one that cannot be read does not hold the others up.
#[derive(Debug, Default)]
pub struct Checking {
    last: String,
}

struct Waiting {
    id: String,
    workspace_id: String,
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
    const FROM: &str =
        "SELECT id, workspace_id, name, type, width IS NOT NULL, sha256, size, checked < ?2,
               ?3 AND (scan IS NULL OR scan = 'waiting')
        FROM attachments WHERE id > ?1";
    let read = |row: &rusqlite::Row| {
        Ok(Waiting {
            id: row.get(0)?,
            workspace_id: row.get(1)?,
            name: row.get(2)?,
            kind: row.get(3)?,
            shown: row.get(4)?,
            sha256: row.get(5)?,
            size: row.get(6)?,
            to_check: row.get(7)?,
            to_scan: row.get(8)?,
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

/// Looks at the next file that needs it. False if there was none until the end of the list, where it begins
/// again. What cannot be read now is looked at in the next round.
pub fn check_next(app: &App, place: &mut Checking) -> Result<bool> {
    let scanner = app.scanner();
    // While it does not answer, only the checks that need none go on.
    let scan = scanner.is_some_and(|scanner| scanner.down_since().is_none());
    let Some(file) = app.read(|connection| next(connection, &place.last, scan))? else {
        place.last.clear();
        return Ok(false);
    };
    place.last.clone_from(&file.id);
    let bytes = match app.store().get(&key(&file.workspace_id, &file.id), None) {
        Ok(bytes) => bytes,
        // A database older than what is kept of the removed files. There is nothing to look at.
        Err(StoreError::Missing) => return Ok(true),
        Err(error) => return Err(store_error(error)),
    };
    if file.to_check {
        keep(
            app,
            &file.id,
            &look_again(&file.name, &file.kind, file.shown, &bytes),
        )?;
    }
    if let Some(scanner) = scanner.filter(|_| file.to_scan) {
        let verdict = match scanner.scan(&bytes) {
            Ok(verdict) => verdict,
            // It is noted.
            Err(_) => return Ok(true),
        };
        app.write(|tx| {
            let state = match &verdict {
                Verdict::Clean => "clean",
                Verdict::Infected(_) => "infected",
            };
            let sql = "UPDATE attachments SET scan = ?2 WHERE id = ?1";
            // It may be removed by now.
            if tx.execute(sql, (&file.id, state))? == 0 {
                return Ok(());
            }
            let Verdict::Infected(signature) = &verdict else {
                return Ok(());
            };
            let sql = "SELECT author_kind, author_id FROM attachments WHERE id = ?1";
            let (author_kind, author_id): (String, String) =
                tx.query_row(sql, [&file.id], |row| Ok((row.get(0)?, row.get(1)?)))?;
            records::found(
                tx,
                &Find {
                    workspace_id: &file.workspace_id,
                    attachment_id: Some(&file.id),
                    author_kind: &author_kind,
                    author_id: &author_id,
                    kind: &file.kind,
                    size: file.size,
                    sha256: &file.sha256,
                    signature,
                },
            )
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
pub(super) fn keep(app: &App, id: &str, examined: &Examined) -> Result<()> {
    app.write(|tx| {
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
    })
}

/// Drops the counts and the finds of long ago, and frees what waits for an antivirus that the instance has no more.
/// When the server starts, and once a day.
pub fn tidy(app: &App) -> Result<()> {
    let day = 24 * 60 * 60;
    let before = Timestamp::now().plus_seconds(-records::KEPT_DAYS * day);
    app.write(|tx| {
        tx.execute(
            "DELETE FROM file_refusals WHERE day < ?1",
            [records::day(before)],
        )?;
        tx.execute("DELETE FROM infected_files WHERE created_at < ?1", [before])?;
        if app.scanner().is_none() {
            tx.execute(
                "UPDATE attachments SET scan = NULL WHERE scan = 'waiting'",
                [],
            )?;
        }
        Ok(())
    })
}
