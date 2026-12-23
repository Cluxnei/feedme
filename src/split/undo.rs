//! Back to 1.x, with everything that was written since: one database again, made from `platform.db` and the workspaces'
//! files, and checked against them row by row as the conversion is (`tables`).
//!
//! Ids stay, with two exceptions. In 1.x the events of all workspaces share one sequence, and since the conversion each
//! file counts for itself. So the events that came from 1.x keep their ids, and the ones since are numbered again, in the
//! order in which they happened, after the highest id of any file. A client that follows a workspace from an id it
//! saw is then sent the events since the conversion once more, and misses none. The same goes for the numbers
//! of the search index, which nobody sees.
//!
//! What 2.x has here goes to a folder `undone`, and stays. **The new `feedme.db` in its place is what decides**: cut
//! short before, nothing changed; after, `undo` goes on from there, and never writes to that database again, since
//! 1.x may have.

use std::fs;
use std::path::Path;

use rusqlite::Connection;

use super::tables::{
    self, Columns, MOVED, Moved, NEW_IN_PLATFORM, NEW_IN_WORKSPACE, Tallies, To, in_workspace,
};
use super::{Origin, Report, Steps, attach, close, hold, hurry, is_database, reopen, wrong};
use crate::db::{FIRST, Home, PLATFORM, WORKSPACE, create, sync};
use crate::service::query_all;
use crate::{Error, Result, os};

const SCRATCH: &str = "undo.tmp";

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
    let undone = (1..)
        .map(|n| match n {
            1 => home.join("undone"),
            n => home.join(&format!("undone-{n}")),
        })
        // One with the workspaces and no platform.db is this one, cut short.
        .find(|folder| !folder.join("platform.db").exists())
        .expect("there is always another number");
    os::private_directory(&undone).map_err(Error::internal)?;
    if home.workspaces().exists() {
        fs::rename(home.workspaces(), undone.join("workspaces")).map_err(Error::internal)?;
        steps("the workspaces are out of the way")?;
    }
    fs::rename(home.platform(), undone.join("platform.db")).map_err(Error::internal)?;
    os::sync_directory(&undone).map_err(Error::internal)?;
    os::sync_directory(&home.folder()).map_err(Error::internal)?;
    steps("platform.db is out of the way")?;
    let _ = fs::remove_dir(home.join(SCRATCH));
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
    }
    Ok(())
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
    let file_of = |id: &str| home.workspaces().join(format!("{id}.db"));

    // What there is, before anything is written. A file that does not open stops it here.
    let mut before = Tallies::new();
    tables::tally_platform(&mut before, platform, &columns, false)?;
    let mut size = super::size_of(&home.platform());
    for id in &ids {
        let path = file_of(id);
        // Brings the -wal into the file, too.
        let file = hold(&path)?;
        if version(&file)? > expected.1 {
            return Err(wrong(format_args!(
                "the workspace {id} is from a later version than this one. Nothing was changed"
            )));
        }
        check_known(&file, &columns, false)?;
        tables::check_sound(&file, &format!("the workspace {id}"), false)?;
        tables::tally_workspace(&mut before, &file, id, &columns, false)?;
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

    if scratch.exists() {
        fs::remove_dir_all(scratch).map_err(Error::internal)?;
    }
    os::private_directory(scratch).map_err(Error::internal)?;
    // `platform` is held, and lets nobody else read it.
    let of_platform = scratch.join("platform.copy");
    crate::db::copy(platform, &of_platform)?;
    let made = scratch.join("feedme.db");
    make_first(&made, &of_platform, &ids, &file_of, &columns, origin)?;
    crate::db::remove(&of_platform)?;
    steps("the database of 1.x is made")?;

    let first = reopen(&made)?;
    tables::check_sound(&first, "the database of 1.x", true)?;
    let after = tables::tally_first(&first, &columns, false)?;
    tables::check_same(&before, &after)?;
    steps("it is checked")?;
    Ok(Report {
        workspaces: ids.len(),
        rows: before
            .into_iter()
            .map(|(table, tally)| (table, tally.rows))
            .collect(),
    })
}

/// The triggers with which 1.x gives a new workspace its board: these have theirs.
const TRIGGERS: [&str; 2] = ["workspaces_get_board_settings", "board_settings_get_board"];

fn make_first(
    path: &Path,
    platform: &Path,
    ids: &[String],
    file_of: &dyn Fn(&str) -> std::path::PathBuf,
    columns: &Columns,
    origin: &Origin,
) -> Result<()> {
    let mut first = create(path)?;
    tables::migrate_first(&mut first)?;
    hurry(&first)?;
    let mut triggers = Vec::new();
    for name in TRIGGERS {
        let sql = "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1";
        triggers.push(first.query_row(sql, [name], |row| row.get::<_, String>(0))?);
        first.execute_batch(&format!("DROP TRIGGER {name}"))?;
    }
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
        attach(&first, &file_of(id), "old")?;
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
                    // Another number for one that is taken. SQLite finds a free one for null.
                    let free = "iif(id IN (SELECT id FROM main.search_entries), NULL, id)";
                    for column in &mut from {
                        if *column == "id" {
                            *column = free;
                        }
                    }
                    tx.execute(&super::insert(table, &into, table, &from, "true"), [])?;
                }
                To::Workspace(_) => {
                    tx.execute(&super::insert(table, &into, table, &from, "true"), [])?;
                }
            }
        }
        tx.commit()?;
        first.execute_batch("DETACH old")?;
    }

    let from = events.replacen(
        "id",
        "max(?1, (SELECT coalesce(max(id), 0) FROM main.events))
             + row_number() OVER (ORDER BY created_at, workspace_id, id)",
        1,
    );
    first.execute(
        &format!(
            "INSERT INTO main.events ({events})
             SELECT {from} FROM temp.later ORDER BY created_at, workspace_id, id"
        ),
        [highest],
    )?;
    first.execute_batch("DROP TABLE temp.later")?;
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
