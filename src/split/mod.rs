//! From 1.x, which had everything in one database, to `platform.db` and a file for each workspace; and back (`undo`).
//!
//! It happens by itself, the first time that 2.x opens the folder of a 1.x, and is made so that it can be killed at any
//! point and started again:
//!
//! 1. Nobody else has the old database open, it has nothing that would be left behind, and there is room.
//! 2. A copy of it, in `split.tmp`, is brought to the last schema of 1.x. All the rest reads the copy.
//! 3. The new files are made there too, one after the other.
//! 4. They are read back, and have to have every row of every table, and nothing else (`tables`).
//! 5. They are moved to their places, `platform.db` last. **That there is a `platform.db` is what decides**: before,
//!    all of this starts over from the old database; after, only what follows is left to do.
//! 6. The old database gets another name, `feedme.v1.db`, and stays. A text takes its name, so that a 1.x which is
//!    started here says so instead of starting empty.
//!
//! Nothing is deleted: not the old database, nor what is left in `split.tmp`, which another conversion makes anew.
//! `forget` does it when somebody asks.

pub mod tables;
mod undo;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::db::{Home, PLATFORM, WORKSPACE, copy, create, remove, sync};
use crate::service::query_all;
use crate::time::Timestamp;
use crate::{Error, Result, os};
use tables::{Columns, MOVED, Moved, Tallies, To, in_workspace};
pub use undo::undo;

const SCRATCH: &str = "split.tmp";
/// In the folder of the new files while they are on their way to their place: they are nobody's yet.
const UNFINISHED: &str = "unfinished";

/// What a platform.db says of the database that it came from.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Origin {
    /// The name that the old database has from then on.
    kept_as: String,
    /// When, in milliseconds.
    at: i64,
    /// Whether it has that name already.
    #[serde(default)]
    settled: bool,
    /// If going back was begun, what the database of 1.x that it makes is marked with, to know it again.
    #[serde(default)]
    undoing: Option<i32>,
    last_account_event: i64,
    /// When each migration of 1.x was applied.
    migrations: Vec<(String, i64)>,
}

impl Origin {
    fn read(platform: &Connection) -> Result<Option<Self>> {
        if !platform.table_exists(None, "settings")? {
            return Ok(None);
        }
        let sql = "SELECT value FROM settings WHERE name = 'origin'";
        let value: Option<String> = platform.query_row(sql, [], |row| row.get(0)).optional()?;
        let value = value.map(|value| serde_json::from_str(&value));
        value.transpose().map_err(Error::internal)
    }

    fn write(&self, platform: &Connection) -> Result<()> {
        platform.execute(
            "INSERT INTO settings (name, value) VALUES ('origin', ?1)
             ON CONFLICT DO UPDATE SET value = excluded.value",
            [json!(self).to_string()],
        )?;
        Ok(())
    }
}

/// What a conversion found and made.
#[derive(Debug)]
pub struct Report {
    pub workspaces: usize,
    /// Each table of 1.x, with its rows.
    pub rows: Vec<(&'static str, u64)>,
}

/// Called after each step, by its name. A test stops there, as if the process had been killed.
type Steps<'a> = &'a mut dyn FnMut(&str) -> Result<()>;

fn wrong(what: impl std::fmt::Display) -> Error {
    Error::internal(anyhow::anyhow!("{what}"))
}

/// Whether there is a SQLite database here. The text that takes a converted one's place is none.
fn is_database(path: &Path) -> Result<bool> {
    let mut start = [0; 16];
    match fs::File::open(path).and_then(|mut file| file.read_exact(&mut start)) {
        Ok(()) => Ok(&start == b"SQLite format 3\0"),
        Err(error) => match error.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::UnexpectedEof => Ok(false),
            _ => Err(wrong(format_args!("{}: {error}", path.display()))),
        },
    }
}

/// Opens a database that nobody else may have open, for as long as this has it, with all of it in its one file.
fn hold(path: &Path) -> Result<Connection> {
    let refused = |error: rusqlite::Error| match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => wrong(format_args!(
            "{} is open in another process: stop every feedme that uses it, and start again. Nothing was changed",
            path.display()
        )),
        _ => wrong(format_args!("{}: {error}", path.display())),
    };
    let open = || -> rusqlite::Result<Connection> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let held = Connection::open_with_flags(path, flags)?;
        held.busy_timeout(Duration::from_secs(5))?;
        // Every connection in WAL holds the file, idle ones too, so this fails if there is another.
        held.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
        held.execute_batch("BEGIN EXCLUSIVE; COMMIT")?;
        held.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(held)
    };
    open().map_err(refused)
}

/// Converts what 1.x left here, if it did. Call it alone (`Home::alone`).
pub fn convert_if_needed(home: &Home) -> Result<()> {
    convert_in_steps(home, &mut |_| Ok(()))
}

fn convert_in_steps(home: &Home, steps: Steps) -> Result<()> {
    if home.platform().exists() {
        return finish(home, steps);
    }
    if !is_database(&home.first)? {
        return Ok(());
    }
    let old = hold(&home.first)?;
    tables::check_known(&old)?;
    let workspaces = home.workspaces();
    if workspaces.exists() && !workspaces.join(UNFINISHED).exists() && home.has_workspaces() {
        return Err(wrong(format_args!(
            "there are workspaces of 2.x in {}, and a database of 1.x beside them: move one of the two away. \
             Nothing was changed",
            workspaces.display()
        )));
    }
    check_room(home)?;
    tracing::info!(
        "converting {} to a file for each workspace",
        home.first.display()
    );
    let scratch = home.join(SCRATCH);
    let report = build(&old, &home.first, &scratch, steps)?;

    // What was cut short between the two moves below. It is made anew from the same database.
    if workspaces.exists() {
        fs::remove_dir_all(&workspaces).map_err(Error::internal)?;
    }
    fs::rename(scratch.join("workspaces"), &workspaces).map_err(Error::internal)?;
    os::sync_directory(&home.folder()).map_err(Error::internal)?;
    steps("workspaces are in place")?;
    fs::rename(scratch.join("platform.db"), home.platform()).map_err(Error::internal)?;
    os::sync_directory(&home.folder()).map_err(Error::internal)?;
    drop(old);
    steps("platform.db is in place")?;
    finish(home, steps)?;
    let rows: u64 = report.rows.iter().map(|(_, rows)| rows).sum();
    tracing::info!(
        "converted {} workspaces, and all {rows} rows are there",
        report.workspaces
    );
    Ok(())
}

/// After `platform.db` is in its place: gives the old database its other name.
fn finish(home: &Home, steps: Steps) -> Result<()> {
    let marker = home.workspaces().join(UNFINISHED);
    if marker.exists() {
        fs::remove_file(&marker).map_err(Error::internal)?;
    }
    steps("the workspaces are somebody's")?;
    let is_first = is_database(&home.first)?;
    let platform = Connection::open(home.platform())?;
    platform.busy_timeout(Duration::from_secs(5))?;
    let origin = Origin::read(&platform)?;
    let Some(mut origin) = origin.filter(|origin| !origin.settled || is_first) else {
        if is_first {
            return Err(two_of_them(home));
        }
        return Ok(());
    };
    if is_first && undo::is_ours(home, &origin)? {
        return Err(wrong(
            "going back to 1.x was cut short: run `feedme admin split undo` again to end it, and then start 1.x",
        ));
    }
    if origin.settled {
        return Err(two_of_them(home));
    }
    let kept = home.join(&origin.kept_as);
    if is_first {
        if kept.exists() {
            return Err(two_of_them(home));
        }
        // Closed again before it moves: some systems do not rename what is open.
        drop(hold(&home.first)?);
        fs::rename(&home.first, &kept).map_err(Error::internal)?;
        os::sync_directory(&home.folder()).map_err(Error::internal)?;
        steps("the old database has its other name")?;
    }
    leave_a_note(home, &origin.kept_as)?;
    steps("a text has its name")?;
    origin.settled = true;
    origin.write(&platform)
}

fn two_of_them(home: &Home) -> Error {
    wrong(format_args!(
        "{} is a database of 1.x, and {} is there already: which of them is the right one? Move the other away, \
         platform.db together with the folder `workspaces`. Nothing was changed",
        home.first.display(),
        home.platform().display()
    ))
}

/// In the place of the old database. A 1.x that finds it says "file is not a database".
fn leave_a_note(home: &Home, kept_as: &str) -> Result<()> {
    let text = format!(
        "This is not a database any more. feedme 2 keeps its data in platform.db and in workspaces/, beside this file.\n\
         What was here is now {kept_as}, as feedme 1 left it. To go back to feedme 1 with everything written since,\n\
         run `feedme admin split undo`: https://github.com/Cluxnei/feedme/blob/main/docs/operations.md\n"
    );
    let partial = home.join(".note.partial");
    remove(&partial)?;
    drop(os::private_file(&partial, true).map_err(Error::internal)?);
    fs::write(&partial, text).map_err(Error::internal)?;
    sync(&partial)?;
    fs::rename(&partial, &home.first).map_err(Error::internal)?;
    os::sync_directory(&home.folder()).map_err(Error::internal)
}

fn size_of(path: &Path) -> u64 {
    if path.is_dir() {
        let files = fs::read_dir(path).into_iter().flatten().flatten();
        return files.map(|file| size_of(&file.path())).sum();
    }
    fs::metadata(path).map_or(0, |about| about.len())
}

/// The copy, the new files, and as much again for what SQLite needs meanwhile. The old database stays beside them.
fn check_room(home: &Home) -> Result<()> {
    let needed = 3 * size_of(&home.first);
    // What an earlier attempt left is written over.
    let free = os::free_space(&home.folder()).map_err(Error::internal)?;
    let free = free + size_of(&home.join(SCRATCH));
    if free >= needed {
        return Ok(());
    }
    let mb = |bytes: u64| bytes.div_ceil(1024 * 1024);
    Err(wrong(format_args!(
        "converting the database needs {} MB free in {}, and there are {}. Nothing was changed",
        mb(needed),
        home.folder().display(),
        free / (1024 * 1024)
    )))
}

/// A name for the old database that nothing has yet: `feedme.v1.db`, or `feedme.v1-2.db` after having gone back once.
fn free_name(first: &Path) -> String {
    let stem = first.file_stem().unwrap_or_default().to_string_lossy();
    let names = (2..).map(|n| format!("{stem}.v1-{n}.db"));
    std::iter::once(format!("{stem}.v1.db"))
        .chain(names)
        .find(|name| !first.with_file_name(name).exists())
        .expect("there is always another number")
}

/// Makes and checks all the new files in a folder of their own, which is emptied first. Only reads `old`.
fn build(old: &Connection, first: &Path, scratch: &Path, steps: Steps) -> Result<Report> {
    if scratch.exists() {
        fs::remove_dir_all(scratch).map_err(Error::internal)?;
    }
    let workspaces = scratch.join("workspaces");
    os::private_directory(&workspaces).map_err(Error::internal)?;
    drop(os::private_file(&workspaces.join(UNFINISHED), true).map_err(Error::internal)?);
    let copied = scratch.join("copy.db");
    copy(old, &copied)?;
    steps("the database is copied")?;
    let mut source = Connection::open(&copied)?;
    let applied: Vec<(String, i64)> = query_all(
        &source,
        "SELECT name, applied_at FROM schema_migrations ORDER BY name",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    tables::migrate_first(&mut source)?;
    tables::check_sound(&source, "the old database", true)?;
    steps("the copy is brought to the last 1.x")?;

    let columns = tables::columns_of_first()?;
    let ids: Vec<String> = query_all(
        &source,
        "SELECT id FROM workspaces ORDER BY id",
        [],
        |row| row.get(0),
    )?;
    let last_account_event = source.query_row(
        "SELECT coalesce(max(id), 0) FROM events WHERE workspace_id IS NULL",
        [],
        |row| row.get(0),
    )?;
    let origin = Origin {
        kept_as: free_name(first),
        at: Timestamp::now().0,
        settled: false,
        undoing: None,
        last_account_event,
        migrations: applied,
    };
    make_platform(&scratch.join("platform.db"), &copied, &columns, &origin)?;
    steps("platform.db is made")?;
    for id in &ids {
        make_workspace(&workspaces.join(format!("{id}.db")), &copied, &columns, id)?;
        steps("a workspace is made")?;
    }

    let before = tables::tally_first(&source, &columns, true)?;
    let mut after = Tallies::new();
    let platform = reopen(&scratch.join("platform.db"))?;
    tables::check_sound(&platform, "platform.db", false)?;
    tables::tally_platform(&mut after, &platform, &columns, true)?;
    for id in &ids {
        let file = reopen(&workspaces.join(format!("{id}.db")))?;
        tables::check_sound(&file, &format!("the workspace {id}"), true)?;
        tables::tally_workspace(&mut after, &file, id, &columns, true)?;
    }
    tables::check_same(&before, &after)?;
    // `check_sound` asks the search index with a write that changes nothing: what it left goes too.
    for id in &ids {
        sync(&workspaces.join(format!("{id}.db")))?;
    }
    sync(&scratch.join("platform.db"))?;
    os::sync_directory(&workspaces).map_err(Error::internal)?;
    os::sync_directory(scratch).map_err(Error::internal)?;
    steps("all of it is checked")?;
    Ok(Report {
        workspaces: ids.len(),
        rows: before
            .into_iter()
            .map(|(table, tally)| (table, tally.rows))
            .collect(),
    })
}

fn reopen(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Ok(Connection::open_with_flags(path, flags)?)
}

/// For files that are nobody's until they are whole: a crash throws them away.
fn hurry(connection: &Connection) -> Result<()> {
    connection.pragma_update(None, "journal_mode", "MEMORY")?;
    connection.pragma_update(None, "synchronous", "OFF")?;
    connection.pragma_update(None, "foreign_keys", false)?;
    Ok(())
}

fn attach(connection: &Connection, path: &Path, name: &str) -> Result<()> {
    let path = path
        .to_str()
        .ok_or_else(|| wrong("the folder of the database has a name that is not Unicode"))?;
    connection.execute(&format!("ATTACH ?1 AS {name}"), [path])?;
    Ok(())
}

/// The query that moves some rows of a table.
fn insert(target: &str, into: &[&str], source: &str, from: &[&str], which: &str) -> String {
    format!(
        "INSERT INTO main.{target} ({}) SELECT {} FROM old.{source} WHERE {which}",
        into.join(", "),
        from.join(", ")
    )
}

fn make_platform(path: &Path, source: &Path, columns: &Columns, origin: &Origin) -> Result<()> {
    let mut connection = create(path)?;
    PLATFORM.apply(&mut connection, None)?;
    hurry(&connection)?;
    attach(&connection, source, "old")?;
    let tx = connection.transaction()?;
    for Moved { table, to } in MOVED {
        let from: Vec<&str> = columns[*table].iter().map(String::as_str).collect();
        match to {
            To::Platform if *table == "workspaces" => {
                let into = [&from[..], &["state"]].concat();
                let from = [&from[..], &["'active'"]].concat();
                tx.execute(&insert(table, &into, table, &from, "true"), [])?;
            }
            To::Platform => {
                tx.execute(&insert(table, &from, table, &from, "true"), [])?;
            }
            To::Events => {
                let mut from = from;
                from.retain(|column| *column != "workspace_id");
                let none = "workspace_id IS NULL";
                tx.execute(&insert("account_events", &from, table, &from, none), [])?;
            }
            To::Workspace(_) => {}
        }
    }
    origin.write(&tx)?;
    tx.commit()?;
    connection.execute_batch("DETACH old")?;
    close(connection)
}

/// Who is named in the rows of a workspace, by id and kind.
const NAMED: &str = "
    SELECT actor_id AS id, actor_kind AS kind FROM old.events WHERE workspace_id = ?1
    UNION SELECT assignee_id, assignee_kind FROM old.cards WHERE workspace_id = ?1
    UNION SELECT description_by_id, description_by_kind FROM old.cards WHERE workspace_id = ?1
    UNION SELECT cl.agent_id, 'agent' FROM old.card_claims cl
        JOIN old.cards c ON c.id = cl.card_id WHERE c.workspace_id = ?1
    UNION SELECT m.author_id, m.author_kind FROM old.card_comments m
        JOIN old.cards c ON c.id = m.card_id WHERE c.workspace_id = ?1
    UNION SELECT v.author_id, v.author_kind FROM old.page_versions v
        JOIN old.pages p ON p.id = v.page_id WHERE p.workspace_id = ?1
    UNION SELECT author_id, author_kind FROM old.attachments WHERE workspace_id = ?1";

fn make_workspace(path: &Path, source: &Path, columns: &Columns, id: &str) -> Result<()> {
    let mut connection = create(path)?;
    WORKSPACE.apply(&mut connection, None)?;
    hurry(&connection)?;
    attach(&connection, source, "old")?;
    let tx = connection.transaction()?;
    tx.execute(
        "INSERT INTO meta (one, workspace_id, last_event_of_1x)
         SELECT 1, ?1, coalesce(max(id), 0) FROM old.events WHERE workspace_id = ?1",
        [id],
    )?;
    // Somebody whose account is not there, which 1.x never does, is called what 1.x would call them.
    tx.execute(
        &format!(
            "INSERT OR IGNORE INTO actors (id, kind, name, username)
             SELECT n.id, n.kind, coalesce(u.display_name, a.name, 'system'), u.username
             FROM ({NAMED}) n
             LEFT JOIN old.users u ON n.kind = 'user' AND u.id = n.id
             LEFT JOIN old.agents a ON n.kind = 'agent' AND a.id = n.id
             WHERE n.id IS NOT NULL"
        ),
        [id],
    )?;
    for Moved { table, to } in MOVED {
        let which = match to {
            To::Platform => continue,
            To::Workspace(which) => which,
            To::Events => "workspace_id = ?1",
        };
        let from: Vec<&str> = columns[*table].iter().map(String::as_str).collect();
        let into = in_workspace(&columns[*table]);
        tx.execute(&insert(table, &into, table, &from, which), [id])?;
    }
    tx.commit()?;
    connection.execute_batch("DETACH old")?;
    close(connection)
}

fn close(connection: Connection) -> Result<()> {
    connection.pragma_update(None, "journal_mode", "DELETE")?;
    connection
        .close()
        .map_err(|(_, error)| Error::internal(error))
}

/// Does all of a conversion but the end, on a database that stays as it is, a backup say, in a folder that is deleted
/// afterwards. For whoever wants to know before the day.
pub fn check(database: &Path) -> Result<Report> {
    if !is_database(database)? {
        return Err(wrong(format_args!(
            "{} is no database of 1.x",
            database.display()
        )));
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let old = Connection::open_with_flags(database, flags)?;
    old.busy_timeout(Duration::from_secs(5))?;
    tables::check_known(&old)?;
    let home = Home::new(database);
    check_room(&home)?;
    let scratch = home.join(&format!("split-check-{}.tmp", std::process::id()));
    let report = build(&old, database, &scratch, &mut |_| Ok(()));
    // Made here, under a name of this process.
    let _ = fs::remove_dir_all(&scratch);
    report
}

/// What `forget` deletes, with its size.
pub fn forgettable(home: &Home) -> Result<Vec<(PathBuf, u64)>> {
    let mut found = Vec::new();
    if let Some(origin) = origin_of(home)?.filter(|origin| origin.settled) {
        found.push(home.join(&origin.kept_as));
    }
    found.push(home.join(SCRATCH));
    found.retain(|path| path.exists());
    Ok(found
        .into_iter()
        .map(|path| (path.clone(), size_of(&path)))
        .collect())
}

fn origin_of(home: &Home) -> Result<Option<Origin>> {
    if !home.platform().exists() {
        return Ok(None);
    }
    let platform = Connection::open(home.platform())?;
    platform.busy_timeout(Duration::from_secs(5))?;
    Origin::read(&platform)
}

/// Deletes the old database of 1.x and what the conversion left. Going back is then only possible with `undo`.
pub fn forget(home: &Home) -> Result<()> {
    for (path, _) in forgettable(home)? {
        let deleted = match path.is_dir() {
            true => fs::remove_dir_all(&path),
            false => fs::remove_file(&path),
        };
        deleted.map_err(|error| wrong(format_args!("{}: {error}", path.display())))?;
    }
    Ok(())
}
