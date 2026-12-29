//! Back to 1.x, with everything that was written since: one database again, made from `platform.db` and the workspaces'
//! files, and checked against them row by row as the conversion is (`tables`).
//!
//! Ids stay, with two exceptions. In 1.x the events of all workspaces share one sequence, and since the conversion each
//! file counts for itself. So the events that came from 1.x keep their ids, and the ones since are numbered again, in the
//! order in which they happened, after the highest id of any file. A client that follows a workspace from an id it
//! saw is then sent the events since the conversion once more, and misses none. The same goes for the numbers
//! of the search index, which nobody sees, and what counts the events (`overview_read`) goes on where it was.
//!
//! What 2.x has here goes to a folder `undone`, and stays. **The new `feedme.db` in its place is what decides**: cut
//! short before, nothing changed; after, `undo` goes on from there, and never writes to that database again, since
//! 1.x may have.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use rusqlite::Connection;

use super::tables::{
    self, Columns, Index, MOVED, Moved, NEW_IN_PLATFORM, NEW_IN_WORKSPACE, Tallies, To,
    in_workspace,
};
use super::{Origin, Report, Steps, attach, close, hold, hurry, is_database, reopen, wrong};
use crate::db::{FIRST, Home, PLATFORM, WORKSPACE, create, ours, sync};
use crate::service::query_all;
use crate::{Error, Result, os};

pub(super) const SCRATCH: &str = "undo.tmp";

/// Whether the database of 1.x that is here is the one that going back made.
pub(super) fn is_ours(home: &Home, origin: &Origin) -> Result<bool> {
    let Some(mark) = origin.undoing else {
        return Ok(false);
    };
    let first = reopen(&home.first)?;
    let found: i32 = first.pragma_query_value(None, "user_version", |row| row.get(0))?;
    Ok(found == mark)
}

/// Goes back to 1.x. Nobody else may have the instance open, and no task may wait.
pub fn undo(home: &Home) -> Result<Report> {
    home.alone(|| undo_in_steps(home, &mut |_| Ok(())))
}

pub(super) fn undo_in_steps(home: &Home, steps: Steps) -> Result<Report> {
    if !home.platform().exists() {
        return Err(wrong(format_args!(
            "there is no {}: there is nothing to go back from",
            home.platform().display()
        )));
    }
    let platform = hold(&home.platform())?;
    let mut origin = Origin::read(&platform)?.unwrap_or(Origin {
        // One that never was a 1.x can become one.
        kept_as: super::free_name(&home.first),
        at: crate::time::Timestamp::now().0,
        settled: true,
        undoing: None,
        last_account_event: 0,
        migrations: Vec::new(),
    });
    let mut report = Report {
        workspaces: 0,
        rows: Vec::new(),
    };
    if !is_database(&home.first)? {
        ours::check_name(&home.first)?;
        ours::check_place(&home.join(SCRATCH))?;
        let waiting: i64 =
            platform.query_row("SELECT count(*) FROM tasks", [], |row| row.get(0))?;
        if waiting > 0 {
            return Err(wrong(format_args!(
                "{waiting} changes wait for a workspace's file that cannot be written to: see `feedme admin \
                 status`. Nothing was changed"
            )));
        }
        let scratch = home.join(SCRATCH);
        report = build(home, &platform, &scratch, &origin, steps)?;
        let made = scratch.join("feedme.db");
        let mark = i32::from_le_bytes(
            uuid::Uuid::now_v7().as_bytes()[12..]
                .try_into()
                .expect("four"),
        );
        let first = reopen(&made)?;
        first.pragma_update(None, "user_version", mark)?;
        first.close().map_err(|(_, error)| Error::internal(error))?;
        sync(&made)?;
        origin.undoing = Some(mark);
        origin.write(&platform)?;
        steps("it is written down")?;
        fs::rename(&made, &home.first).map_err(Error::internal)?;
        os::sync_directory(&home.folder()).map_err(Error::internal)?;
        steps("the database of 1.x is in place")?;
    } else if !is_ours(home, &origin)? {
        return Err(super::two_of_them(home));
    }
    drop(platform);
    // One of ours with no platform.db is this one, cut short.
    let is_this = |folder: &Path| !folder.join("platform.db").exists();
    let undone = ours::next_of(&home.folder(), "undone", is_this)?;
    ours::open(&undone)?;
    if home.workspaces().exists() {
        fs::rename(home.workspaces(), undone.join("workspaces")).map_err(Error::internal)?;
        steps("the workspaces are out of the way")?;
    }
    fs::rename(home.platform(), undone.join("platform.db")).map_err(Error::internal)?;
    os::sync_directory(&undone).map_err(Error::internal)?;
    os::sync_directory(&home.folder()).map_err(Error::internal)?;
    steps("platform.db is out of the way")?;
    if ours::is_ours(&home.join(SCRATCH)) {
        let _ = ours::clear_place(&home.join(SCRATCH));
    }
    Ok(report)
}

/// Refuses files with something that 1.x has no place for: from a later 2.x that added to them.
fn check_known(connection: &Connection, columns: &Columns, platform: bool) -> Result<()> {
    let refuse = |what: String| {
        Err(wrong(format_args!(
            "1.x has no place for {what}, which this version added: going back is no longer possible with it. \
             Nothing was changed"
        )))
    };
    let new = if platform {
        NEW_IN_PLATFORM
    } else {
        NEW_IN_WORKSPACE
    };
    for (table, there) in tables::columns(connection)? {
        if table == "schema_migrations" || new.contains(&table.as_str()) {
            continue;
        }
        let was = match table.as_str() {
            "account_events" => "events",
            other => other,
        };
        let moved = MOVED.iter().find(|moved| moved.table == was);
        let (Some(_), Some(known)) = (moved, columns.get(was)) else {
            return refuse(format!("the table {table}"));
        };
        let known = match platform {
            true => known.iter().map(String::as_str).collect(),
            false => in_workspace(known),
        };
        let state = platform && table == "workspaces";
        let stranger = there
            .iter()
            .find(|column| !known.contains(&column.as_str()) && !(state && *column == "state"));
        if let Some(column) = stranger {
            return refuse(format!("the column {column} of {table}"));
        }
        // Everything of the only one there is has the workspace's id, as it had in 1.x.
        if table == "boards" && !platform {
            if count(connection, "projects")?.is_some_and(|projects| projects > 1) {
                return refuse("a second project of a workspace".into());
            }
            // And with them all frames, their versions and what was said about them.
            if count(connection, "canvases")?.is_some_and(|canvases| canvases > 0) {
                return refuse("the canvases of a workspace".into());
            }
        }
    }
    Ok(())
}

/// How many rows a table that 1.x did not have has. None in a file that this version did not open yet, without the table.
fn count(connection: &Connection, table: &str) -> Result<Option<i64>> {
    if !connection.table_exists(None, table)? {
        return Ok(None);
    }
    let sql = format!("SELECT count(*) FROM {table}");
    Ok(Some(connection.query_row(&sql, [], |row| row.get(0))?))
}

/// The last event of a workspace that `overview` has counted.
fn read_to(connection: &Connection, workspace: &str) -> Result<i64> {
    let sql = "SELECT coalesce((SELECT event_id FROM overview_read WHERE workspace_id = ?1), 0)";
    Ok(connection.query_row(sql, [workspace], |row| row.get(0))?)
}

fn events_after(connection: &Connection, column: &str, workspace: &str, id: i64) -> Result<i64> {
    let sql = format!("SELECT count(*) FROM events WHERE {column} = ?1 AND id > ?2");
    Ok(connection.query_row(&sql, (workspace, id), |row| row.get(0))?)
}

fn build(
    home: &Home,
    platform: &Connection,
    scratch: &Path,
    origin: &Origin,
    steps: Steps,
) -> Result<Report> {
    let columns = tables::columns_of_first()?;
    let expected = (PLATFORM.migrations.len(), WORKSPACE.migrations.len());
    let version = |file: &Connection| -> Result<usize> {
        let version: i64 = file.pragma_query_value(None, "user_version", |row| row.get(0))?;
        Ok(version as usize)
    };
    if version(platform)? != expected.0 {
        return Err(wrong(
            "platform.db is from another version than this one. Nothing was changed",
        ));
    }
    check_known(platform, &columns, true)?;
    let ids: Vec<String> = query_all(
        platform,
        "SELECT id FROM workspaces ORDER BY id",
        [],
        |row| row.get(0),
    )?;
    let file_of = |id: &str| home.workspace(id);

    // What there is, before anything is written. A file that does not open stops it here.
    let mut before = Tallies::new();
    tables::tally_platform(&mut before, platform, &columns, false)?;
    let mut size = super::size_of(&home.platform());
    // How many events of each are not in the counts of `overview` yet.
    let mut uncounted = BTreeMap::new();
    for id in &ids {
        let path = file_of(id)?;
        // Brings the -wal into the file, too.
        let file = hold(&path)?;
        if version(&file)? > expected.1 {
            return Err(wrong(format_args!(
                "the workspace {id} is from a later version than this one. Nothing was changed"
            )));
        }
        check_known(&file, &columns, false)?;
        tables::check_sound(&file, &format!("the workspace {id}"), Index::None)?;
        tables::tally_workspace(&mut before, &file, id, &columns, false)?;
        uncounted.insert(
            id.clone(),
            events_after(&file, "project_id", id, read_to(platform, id)?)?,
        );
        size += super::size_of(&path);
    }
    let free = os::free_space(&home.folder()).map_err(Error::internal)?;
    if free + super::size_of(scratch) < 2 * size {
        let mb = |bytes: u64| bytes.div_ceil(1024 * 1024);
        return Err(wrong(format_args!(
            "going back needs {} MB free in {}, and there are {}. Nothing was changed",
            mb(2 * size),
            home.folder().display(),
            free / (1024 * 1024)
        )));
    }
    steps("what there is was read")?;

    ours::make(scratch)?;
    // `platform` is held, and lets nobody else read it.
    let of_platform = scratch.join("platform.copy");
    crate::db::copy(platform, &of_platform)?;
    let made = scratch.join("feedme.db");
    make_first(&made, &of_platform, &ids, &file_of, &columns, origin)?;
    crate::db::remove(&of_platform)?;
    steps("the database of 1.x is made")?;

    let first = reopen(&made)?;
    tables::check_sound(&first, "the database of 1.x", Index::Texts)?;
    let after = tables::tally_first(&first, &columns, false)?;
    tables::check_same(&before, &after)?;
    for (id, expected) in &uncounted {
        if events_after(&first, "workspace_id", id, read_to(&first, id)?)? != *expected {
            return Err(wrong(format_args!(
                "the counts of the workspace {id} would go on from another event. Nothing was changed"
            )));
        }
    }
    steps("it is checked")?;
    Ok(Report {
        workspaces: ids.len(),
        rows: before
            .into_iter()
            .map(|(table, tally)| (table, tally.rows))
            .collect(),
    })
}

/// The triggers that keep the search index of 1.x, which 2.x has nothing of. The others did their work already.
const TRIGGERS: [&str; 3] = [
    "search_entries_insert",
    "search_entries_update",
    "search_entries_delete",
];

fn make_first(
    path: &Path,
    platform: &Path,
    ids: &[String],
    file_of: &dyn Fn(&str) -> Result<std::path::PathBuf>,
    columns: &Columns,
    origin: &Origin,
) -> Result<()> {
    let mut first = create(path)?;
    tables::migrate_first(&mut first)?;
    hurry(&first)?;
    let triggers = tables::take_triggers(&first, &TRIGGERS)?;
    // The events since the conversion wait here until all are there: `workspace_id` is null for those of accounts.
    let events = columns["events"].join(", ");
    first.execute_batch(&format!(
        "CREATE TEMP TABLE later AS SELECT {events} FROM main.events LIMIT 0"
    ))?;
    let list = |table: &str| -> Vec<&str> { columns[table].iter().map(String::as_str).collect() };

    attach(&first, platform, "old")?;
    let tx = first.transaction()?;
    for Moved { table, to } in MOVED {
        let columns = list(table);
        match to {
            To::Platform => {
                tx.execute(&super::insert(table, &columns, table, &columns, "true"), [])?;
            }
            To::Events => {
                let from = events.replace("workspace_id", "NULL");
                move_events(
                    &tx,
                    &events,
                    &from,
                    "account_events",
                    origin.last_account_event,
                )?;
            }
            To::Workspace(_) => {}
        }
    }
    for (name, applied_at) in &origin.migrations {
        if FIRST.iter().any(|(known, _)| known == name) {
            let sql = "UPDATE main.schema_migrations SET applied_at = ?2 WHERE name = ?1";
            tx.execute(sql, (name, applied_at))?;
        }
    }
    tx.commit()?;
    first.execute_batch("DETACH old")?;

    let mut highest = 0i64;
    for id in ids {
        attach(&first, &file_of(id)?, "old")?;
        let tx = first.transaction()?;
        for Moved { table, to } in MOVED {
            let into = list(table);
            let mut from = in_workspace(&columns[*table]);
            match to {
                To::Platform => {}
                To::Events => {
                    let kept: i64 = tx.query_row(
                        "SELECT coalesce(last_event_of_1x, 0) FROM old.meta",
                        [],
                        |row| row.get(0),
                    )?;
                    move_events(&tx, &events, &from.join(", "), "events", kept)?;
                    let last = "SELECT coalesce(max(id), 0) FROM old.events";
                    highest = highest.max(tx.query_row(last, [], |row| row.get(0))?);
                }
                To::Workspace(_) if *table == "search_entries" => {
                    // Another number for one that is taken, higher than any in this file and the ones before.
                    let last = "SELECT max((SELECT coalesce(max(id), 0) FROM old.search_entries),
                                           (SELECT coalesce(max(id), 0) FROM main.search_entries))";
                    let last: i64 = tx.query_row(last, [], |row| row.get(0))?;
                    let free = "iif(id IN (SELECT id FROM main.search_entries), ?1 + row_number() OVER (), id)";
                    for column in &mut from {
                        if *column == "id" {
                            *column = free;
                        }
                    }
                    tx.execute(&super::insert(table, &into, table, &from, "true"), [last])?;
                }
                To::Workspace(_) => {
                    tx.execute(&super::insert(table, &into, table, &from, "true"), [])?;
                }
            }
        }
        tx.commit()?;
        first.execute_batch("DETACH old")?;
    }

    // In the order in which they happened, and those of one workspace in that of its file, whatever the clock did.
    first.execute(
        "CREATE TEMP TABLE numbered AS
         SELECT at_row, of_workspace, old_id,
                max(?1, (SELECT coalesce(max(id), 0) FROM main.events))
                    + row_number() OVER (ORDER BY at, of_workspace, old_id) AS new_id
         FROM (SELECT rowid AS at_row, workspace_id AS of_workspace, id AS old_id,
                      max(created_at) OVER (PARTITION BY workspace_id ORDER BY id) AS at
               FROM temp.later)",
        [highest],
    )?;
    let from = events.replacen("id", "new_id", 1);
    first.execute_batch(&format!(
        "INSERT INTO main.events ({events})
         SELECT {from} FROM temp.later l JOIN temp.numbered n ON n.at_row = l.rowid ORDER BY new_id;
         CREATE INDEX temp.numbered_of ON numbered (of_workspace, old_id);
         UPDATE main.overview_read AS r
         SET event_id = (SELECT max(new_id) FROM temp.numbered WHERE of_workspace = r.workspace_id AND old_id <= r.event_id)
         WHERE EXISTS (SELECT 1 FROM temp.numbered WHERE of_workspace = r.workspace_id AND old_id <= r.event_id);
         DROP TABLE temp.numbered;
         DROP TABLE temp.later;"
    ))?;
    for sql in triggers {
        first.execute_batch(&sql)?;
    }
    close(first)
}

/// Those up to `kept` go to their place, and the later ones wait for a number.
fn move_events(tx: &Connection, into: &str, from: &str, table: &str, kept: i64) -> Result<()> {
    for (target, which) in [("main.events", "id <= ?1"), ("temp.later", "id > ?1")] {
        let sql =
            format!("INSERT INTO {target} ({into}) SELECT {from} FROM old.{table} WHERE {which}");
        tx.execute(&sql, [kept])?;
    }
    Ok(())
}
