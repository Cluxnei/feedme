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
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::db::{
    Home, PLATFORM, WORKSPACE, copy, create, name_of_workspace, ours, plain, remove, sync,
};
use crate::service::{projects, query_all, search};
use crate::time::Timestamp;
use crate::{Error, Result, os};
use tables::{Columns, Index, MOVED, Moved, Tallies, To, in_workspace};
pub use undo::undo;

const SCRATCH: &str = "split.tmp";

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
        let origin: Option<Self> = value.transpose().map_err(Error::internal)?;
        if let Some(origin) = &origin {
            check_kept_as(&origin.kept_as)?;
        }
        Ok(origin)
    }

    fn write(&self, platform: &Connection) -> Result<()> {
        platform.execute(
            "INSERT INTO settings (name, value) VALUES ('origin', ?1)
             ON CONFLICT DO UPDATE SET value = excluded.value",
            [json!(self).to_string()],
        )?;
        Ok(())
    }

    /// Whether this is the database that it tells of: by its name, and by when each migration was applied to it, which no
    /// other instance shares to the millisecond.
    fn is_of(&self, path: &Path) -> bool {
        let named = path.file_name().is_some_and(|name| *name == *self.kept_as);
        let is_file = fs::symlink_metadata(path).is_ok_and(|about| about.is_file());
        if !named || !is_file || !self.settled || self.migrations.is_empty() {
            return false;
        }
        is_database(path).is_ok_and(|is| is)
            && reopen(path)
                .and_then(|database| applied(&database))
                .is_ok_and(|applied| applied == self.migrations)
    }
}

/// When each migration was applied to a database of 1.x.
fn applied(first: &Connection) -> Result<Vec<(String, i64)>> {
    let sql = "SELECT name, applied_at FROM schema_migrations ORDER BY name";
    query_all(first, sql, [], |row| Ok((row.get(0)?, row.get(1)?)))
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
pub(crate) fn is_database(path: &Path) -> Result<bool> {
    match plain::start(path, 16) {
        Ok(start) => Ok(start == b"SQLite format 3\0"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(wrong(format_args!("{}: {error}", path.display()))),
    }
}

/// Opens a database that nobody else may have open, for as long as this has it, with all of it in its one file.
pub(crate) fn hold(path: &Path) -> Result<Connection> {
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
    if home.has_workspaces() && !ours::is_ours(&workspaces) {
        return Err(wrong(format_args!(
            "there are workspaces of 2.x in {}, and a database of 1.x beside them: move one of the two away. \
             Nothing was changed",
            workspaces.display()
        )));
    }
    // They may be somebody's own, who keeps the database in their home.
    ours::check_place(&workspaces)?;
    ours::check_place(&home.join(SCRATCH))?;
    check_room(home)?;
    tracing::info!(
        "converting {} to a file for each workspace",
        home.first.display()
    );
    let scratch = home.join(SCRATCH);
    let report = build(&old, &home.first, &scratch, steps)?;

    // What was cut short between the two moves below. It is made anew from the same database.
    ours::clear_place(&workspaces)?;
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
    ours::settle(&home.workspaces())?;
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
        "{} in platform.db and in workspaces/, beside this file.\n\
         What was here is now {kept_as}, as feedme 1 left it. To go back to feedme 1 with everything written since,\n\
         run `feedme admin split undo`: https://github.com/Cluxnei/feedme/blob/main/docs/operations.md\n",
        ours::NOTE
    );
    let partial = home.join(".note.partial");
    remove(&partial)?;
    plain::write_new(&partial, text.as_bytes()).map_err(Error::internal)?;
    fs::rename(&partial, &home.first).map_err(Error::internal)?;
    os::sync_directory(&home.folder()).map_err(Error::internal)
}

pub(crate) fn size_of(path: &Path) -> u64 {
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

/// Refuses a name that `free_name` does not give. It is read from a database that may have come from elsewhere, and what
/// has it is moved and deleted.
fn check_kept_as(name: &str) -> Result<()> {
    let number = |rest: &str| {
        let digits = rest.strip_prefix('-');
        rest.is_empty()
            || digits.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let given = name
        .strip_suffix(".db")
        .and_then(|name| name.rsplit_once(".v1"));
    let plain = |stem: &str| !stem.is_empty() && !stem.contains(['/', '\\', '\0']);
    if given.is_some_and(|(stem, rest)| plain(stem) && number(rest)) && os::is_file_name(name) {
        return Ok(());
    }
    Err(wrong(format_args!(
        "platform.db names a database of 1.x that is none of feedme's: {name:?}"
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
    ours::make(scratch)?;
    let workspaces = scratch.join("workspaces");
    // Until it is in its place and platform.db too, what is in it is nobody's yet.
    ours::make(&workspaces)?;
    let copied = scratch.join("copy.db");
    copy(old, &copied)?;
    steps("the database is copied")?;
    let mut source = Connection::open(&copied)?;
    let migrations = applied(&source)?;
    tables::migrate_first(&mut source)?;
    tables::check_sound(&source, "the old database", Index::Texts)?;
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
        migrations,
    };
    make_platform(&scratch.join("platform.db"), &copied, &columns, &origin)?;
    steps("platform.db is made")?;
    for id in &ids {
        make_workspace(&scratch.join(name_of_workspace(id)?), &copied, &columns, id)?;
        steps("a workspace is made")?;
    }

    let before = tables::tally_first(&source, &columns, true)?;
    let mut after = Tallies::new();
    let platform = reopen(&scratch.join("platform.db"))?;
    tables::check_sound(&platform, "platform.db", Index::None)?;
    tables::tally_platform(&mut after, &platform, &columns, true)?;
    for id in &ids {
        let file = reopen(&scratch.join(name_of_workspace(id)?))?;
        tables::check_sound(&file, &format!("the workspace {id}"), Index::Words)?;
        tables::tally_workspace(&mut after, &file, id, &columns, true)?;
    }
    drop(platform);
    tables::check_same(&before, &after)?;
    // `check_sound` asks the search index with a write that changes nothing: what it left goes too.
    for id in &ids {
        sync(&scratch.join(name_of_workspace(id)?))?;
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
    let triggers = tables::take_triggers(&connection, &[])?;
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
    for sql in triggers {
        tx.execute_batch(&sql)?;
    }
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
    projects::begin_with_what_is_there(&tx, id)?;
    // 2.x has one index, of words that SQL does not know how to make. That of 1.x stays behind.
    search::index_all(&tx)?;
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
    // Only if it was made here: the name may be taken.
    if ours::is_ours(&scratch) {
        let _ = ours::clear_place(&scratch);
    }
    report
}

/// What there is of feedme 1, and of having gone back to it, each with its size.
#[derive(Debug, Default)]
pub struct Left {
    /// What `forget` deletes, in that order.
    pub ours: Vec<(PathBuf, u64)>,
    /// What only has such a name: nothing shows that feedme made it.
    pub others: Vec<(PathBuf, u64)>,
}

/// Looks for what is left. A database is feedme's if a `platform.db` that was converted from it says so: the one in use,
/// or one in a folder of ours that going back left.
pub fn forgettable(home: &Home) -> Result<Left> {
    if is_database(&home.first)? {
        return Err(wrong(format_args!(
            "{} is a database of feedme 1 that is in use: start feedme 2, which converts it, or run `feedme admin split \
             undo` again if it was cut short. Nothing was deleted",
            home.first.display()
        )));
    }
    let origin = origin_of(home)?;
    if origin.as_ref().is_some_and(|origin| !origin.settled) {
        return Err(wrong(
            "the conversion was cut short: start feedme 2, which ends it. Nothing was deleted",
        ));
    }
    let (mut named, mut folders) = (Vec::new(), Vec::new());
    let stem = home.first.file_stem().unwrap_or_default();
    let kept = format!("{}.v1", stem.to_string_lossy());
    for file in fs::read_dir(home.folder()).map_err(Error::internal)? {
        let path = file.map_err(Error::internal)?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if check_kept_as(&name).is_ok() {
            named.push(path);
        } else if is_undone(&name) {
            folders.push(path);
        }
    }
    named.sort();
    folders.sort();
    let mut left = Left::default();
    let is_whole = |folder: &PathBuf| ours::is_ours(folder) && folder.join("platform.db").exists();
    let (undone, others): (Vec<_>, Vec<_>) = folders.into_iter().partition(is_whole);
    let sized = |path: PathBuf| {
        let bytes = size_of(&path);
        (path, bytes)
    };
    left.others.extend(others.into_iter().map(sized));
    // One that cannot be read proves nothing.
    let earlier = undone
        .iter()
        .filter_map(|folder| origin_of(&Home::new(&folder.join("feedme.db"))).ok()?);
    let origins: Vec<Origin> = origin.into_iter().chain(earlier).collect();
    for path in named {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if origins.iter().any(|origin| origin.is_of(&path)) {
            left.ours.push(sized(path));
        } else if name.starts_with(&kept) {
            left.others.push(sized(path));
        }
    }
    // After the databases that they are the proof of: whoever is stopped in between can go on.
    left.ours.extend(undone.into_iter().map(sized));
    let work = [SCRATCH, undo::SCRATCH].map(|name| home.join(name));
    let work = work.into_iter().filter(|folder| ours::is_ours(folder));
    left.ours.extend(work.map(sized));
    Ok(left)
}

/// `undone`, `undone-2`, …
fn is_undone(name: &str) -> bool {
    let digits = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    let rest = name.strip_prefix("undone");
    rest.is_some_and(|rest| rest.is_empty() || rest.strip_prefix('-').is_some_and(digits))
}

fn origin_of(home: &Home) -> Result<Option<Origin>> {
    if !home.platform().exists() {
        return Ok(None);
    }
    let platform = Connection::open(home.platform())?;
    platform.busy_timeout(Duration::from_secs(5))?;
    Origin::read(&platform)
}

/// Deletes the old databases of 1.x, and what converting and going back left. Going back is then only possible with `undo`.
pub fn forget(home: &Home) -> Result<()> {
    home.alone(|| {
        for (path, _) in forgettable(home)?.ours {
            let deleted = match path.is_dir() {
                true => ours::clear_place(&path),
                false => remove(&path),
            };
            deleted.map_err(|error| wrong(format_args!("{}: {error}", path.display())))?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use crate::service::canvas::{self, NewCanvas};
    use crate::service::projects::{self, NewProject, ProjectPatch};
    use std::collections::BTreeSet;
    use std::io::Read;

    use super::*;
    use crate::db::WriteTx;
    use crate::service::board::cards::{self, NewCard};
    use crate::service::{Actor, Role, agents, events, workspaces};
    use crate::{App, Config};

    /// The databases that the binaries of the releases of 1.x made, oldest first. Those of 2.x have nothing to convert.
    fn released() -> Vec<(String, Vec<u8>)> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/released");
        let folders = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path());
        let mut found: Vec<_> = folders
            .filter(|path| path.join("feedme.db.gz").exists())
            .map(|path| {
                let file = fs::File::open(path.join("feedme.db.gz")).unwrap();
                let mut bytes = Vec::new();
                flate2::read::GzDecoder::new(file)
                    .read_to_end(&mut bytes)
                    .unwrap();
                (
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    bytes,
                )
            })
            .collect();
        found.sort();
        assert!(found.len() >= 4, "the four of 1.x: {}", found.len());
        found
    }

    fn put(bytes: &[u8]) -> (tempfile::TempDir, Home) {
        let folder = tempfile::tempdir().unwrap();
        let first = folder.path().join("feedme.db");
        fs::write(&first, bytes).unwrap();
        (folder, Home::new(&first))
    }

    /// Every row of the files of 2.x, and the names of what is beside them.
    fn everything(home: &Home) -> BTreeSet<String> {
        let mut all = BTreeSet::new();
        let mut files = vec![home.platform()];
        for file in fs::read_dir(home.workspaces()).unwrap() {
            files.push(file.unwrap().path());
        }
        // Not what SQLite puts beside one.
        files.retain(|file| file.extension().is_some_and(|kind| kind == "db"));
        for file in files {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            let db = Connection::open(&file).unwrap();
            for (table, columns) in tables::columns(&db).unwrap() {
                // When it was converted.
                if matches!(table.as_str(), "schema_migrations" | "settings") {
                    continue;
                }
                let mut tally = tables::Tally::default();
                let list = columns.join(", ");
                tally
                    .count(&db, &format!("SELECT {list} FROM {table}"))
                    .unwrap();
                all.insert(format!("{name} {table} {tally:?}"));
            }
        }
        for file in fs::read_dir(home.folder()).unwrap() {
            let name = file.unwrap().file_name().to_string_lossy().into_owned();
            if !name.ends_with("-shm") && !name.ends_with("-wal") {
                all.insert(name);
            }
        }
        all
    }

    /// Runs `f` with steps that end at the `stop`th, and says whether they got that far.
    fn stopped_at(stop: usize, f: impl FnOnce(Steps) -> Result<()>) -> Option<String> {
        let mut at = 0;
        let mut last = None;
        let mut steps = |name: &str| {
            if at == stop {
                last = Some(name.to_owned());
                return Err(wrong("killed"));
            }
            at += 1;
            Ok(())
        };
        let ended = f(&mut steps);
        assert_eq!(ended.is_err(), last.is_some(), "{ended:?}");
        last
    }

    #[test]
    fn a_conversion_killed_after_any_step_ends_the_same_when_it_starts_again() {
        for (name, bytes) in released() {
            let (_folder, home) = put(&bytes);
            convert_if_needed(&home).unwrap();
            let expected = everything(&home);
            assert!(expected.contains("feedme.v1.db"), "{expected:?}");
            assert_eq!(
                fs::read(home.join("feedme.v1.db")).unwrap(),
                bytes,
                "{name}: it was written to"
            );
            convert_if_needed(&home).unwrap();
            assert_eq!(
                everything(&home),
                expected,
                "{name}: starting again changes something"
            );

            let mut stops = 0;
            loop {
                let (_folder, home) = put(&bytes);
                let step = stopped_at(stops, |steps| convert_in_steps(&home, steps));
                let Some(step) = step else { break };
                // Before the platform is there, the old database is, untouched. After, one of its names is.
                let kept = home.join("feedme.v1.db");
                let old = if kept.exists() { &kept } else { &home.first };
                assert_eq!(fs::read(old).unwrap(), bytes, "{name}, after: {step}");
                convert_if_needed(&home).unwrap_or_else(|e| panic!("{name}, after: {step}: {e:?}"));
                assert_eq!(everything(&home), expected, "{name}, after: {step}");
                stops += 1;
            }
            assert!(stops > 9, "only {stops} steps");
        }
    }

    #[test]
    fn a_conversion_killed_while_it_marked_its_folder_goes_on() {
        let (name, bytes) = released().pop().unwrap();
        for folder in [SCRATCH, "workspaces"] {
            for mark in ["", "feedme made th"] {
                let (_folder, home) = put(&bytes);
                let folder = home.join(folder);
                fs::create_dir(&folder).unwrap();
                fs::write(folder.join(".feedme-made-this"), mark).unwrap();
                convert_if_needed(&home)
                    .unwrap_or_else(|e| panic!("{name}, {}: {e:?}", folder.display()));
                assert!(home.platform().exists() && home.join("feedme.v1.db").exists());
            }
        }
    }

    fn open(home: &Home) -> App {
        App::open(Config::new(&home.first)).unwrap()
    }

    /// One more card, agent and account event, which 1.x then has to have too.
    fn go_on(app: &App) {
        let actor = Actor::System;
        let new = |title: &str| NewCard {
            title: title.into(),
            ..NewCard::default()
        };
        for slug in ["casa", "loja", "casa"] {
            cards::create(app, &actor, slug, new("since the conversion")).unwrap();
        }
        let ana = crate::service::users::by_username(app, &actor, "ana").unwrap();
        crate::service::members::set(app, &actor, "loja", "ana", Role::Admin).unwrap();
        agents::create(app, &Actor::user(ana.id), "loja", "since", Role::Member).unwrap();
        crate::service::users::reset_password(app, &actor, "ana", "another long password").unwrap();
    }

    fn rows(path: &Path) -> Tallies {
        let db = Connection::open(path).unwrap();
        tables::tally_first(&db, &tables::columns_of_first().unwrap(), false).unwrap()
    }

    #[test]
    fn going_back_killed_after_any_step_ends_the_same_when_it_is_run_again() {
        for (name, bytes) in released() {
            let make = || {
                let (folder, home) = put(&bytes);
                go_on(&open(&home));
                (folder, home)
            };
            let (folder, home) = make();
            let before = everything(&home);
            undo(&home).unwrap();
            let expected = rows(&home.first);
            assert!(expected["cards"].rows >= 3);
            assert!(!home.platform().exists() && !home.workspaces().exists());
            // What 2.x had is all there, out of the way.
            let undone = Home::new(&folder.path().join("undone/feedme.db"));
            let kept = everything(&undone);
            let rows_of = |all: &BTreeSet<String>| -> BTreeSet<String> {
                all.iter()
                    .filter(|line| line.contains(" Tally "))
                    .cloned()
                    .collect()
            };
            assert_eq!(rows_of(&kept), rows_of(&before), "{name}");
            // And it can be converted again, beside the database that was kept the first time.
            convert_if_needed(&home).unwrap();
            assert!(home.join("feedme.v1-2.db").exists());
            assert_eq!(
                events_of(&open(&home), "casa").len(),
                events_of_first(&home, "casa")
            );

            let mut stops = 0;
            loop {
                let (_folder, home) = make();
                let step = stopped_at(stops, |steps| undo_steps(&home, steps));
                let Some(step) = step else { break };
                if is_database(&home.first).unwrap() {
                    // 1.x may have been started already: what it wrote stays.
                    let first = Connection::open(&home.first).unwrap();
                    let sql = "UPDATE workspaces SET name = 'since' WHERE slug = 'casa'";
                    first.execute(sql, []).unwrap();
                    drop(first);
                    if home.platform().exists() {
                        let refused = format!("{:?}", convert_if_needed(&home).unwrap_err());
                        assert!(refused.contains("split undo"), "{refused}");
                    }
                    let _ = undo(&home);
                    let first = Connection::open(&home.first).unwrap();
                    let sql = "SELECT name FROM workspaces WHERE slug = 'casa'";
                    let is: String = first.query_row(sql, [], |row| row.get(0)).unwrap();
                    assert_eq!(is, "since", "{name}, after: {step}");
                } else {
                    // Nothing happened yet, and 2.x goes on as well as going back does.
                    drop(open(&home));
                    undo(&home).unwrap_or_else(|e| panic!("{name}, after: {step}: {e:?}"));
                    assert_eq!(rows(&home.first)["cards"].rows, expected["cards"].rows);
                    assert_eq!(rows(&home.first)["events"].rows, expected["events"].rows);
                }
                assert!(!home.platform().exists(), "{name}, after: {step}");
                stops += 1;
            }
            assert!(stops > 6, "only {stops} steps");
        }
    }

    fn undo_steps(home: &Home, steps: Steps) -> Result<()> {
        undo::undo_in_steps(home, steps).map(drop)
    }

    fn events_of(app: &App, slug: &str) -> Vec<events::Event> {
        events::since(app, &Actor::System, slug, 0, 100_000).unwrap()
    }

    fn events_of_first(home: &Home, slug: &str) -> usize {
        let db = Connection::open(home.join("feedme.v1-2.db")).unwrap();
        let sql = "SELECT count(*) FROM events e JOIN workspaces w ON w.id = e.workspace_id WHERE slug = ?1";
        db.query_row(sql, [slug], |row| row.get::<_, i64>(0))
            .unwrap() as usize
    }

    /// What a client that follows a workspace sees, with the last id that it saw as all it knows.
    #[test]
    fn who_follows_a_workspace_misses_nothing_through_it_all() {
        let (_, bytes) = released().pop().unwrap();
        let (_folder, home) = put(&bytes);
        let db = Connection::open(&home.first).unwrap();
        let sql = "SELECT max(e.id) FROM events e JOIN workspaces w ON w.id = e.workspace_id WHERE slug = ?1";
        let last = |slug: &str| -> i64 { db.query_row(sql, [slug], |row| row.get(0)).unwrap() };
        let (casa, loja) = (last("casa"), last("loja"));
        drop(db);

        // Converted: nothing again, and what comes next has a higher id in each.
        let app = open(&home);
        for (slug, last) in [("casa", casa), ("loja", loja)] {
            let news = |after| events::since(&app, &Actor::System, slug, after, 1000).unwrap();
            assert!(news(last).is_empty(), "{slug} repeats something");
            assert_eq!(news(last - 1).len(), 1);
        }
        go_on(&app);
        let since = |app: &App, slug: &str, after| -> Vec<(i64, String)> {
            let events = events::since(app, &Actor::System, slug, after, 1000).unwrap();
            let seen = |event: events::Event| {
                (
                    event.id,
                    format!("{} {} {}", event.verb, event.subject.id, event.payload),
                )
            };
            events.into_iter().map(seen).collect()
        };
        let new = [since(&app, "casa", casa), since(&app, "loja", loja)];
        assert!(new.iter().all(|new| new.len() >= 2));
        drop(app);

        // Back in 1.x, whoever saw all of them is sent them again, in order, and none is missing. In between
        // is another conversion, which keeps the ids of 1.x.
        undo(&home).unwrap();
        let app = open(&home);
        for (slug, first, was) in [("casa", casa, &new[0]), ("loja", loja, &new[1])] {
            let what = |list: &[(i64, String)]| -> Vec<String> {
                list.iter().map(|(_, what)| what.clone()).collect()
            };
            let seen = was.last().unwrap().0;
            assert_eq!(what(&since(&app, slug, seen)), what(was), "{slug}");
            assert_eq!(what(&since(&app, slug, first)), what(was), "{slug}");
        }
    }

    #[test]
    fn what_cannot_be_converted_is_left_as_it_was() {
        let (_, bytes) = released().pop().unwrap();
        let refused = |home: &Home, why: &str| {
            let error = format!("{:?}", convert_if_needed(home).unwrap_err());
            assert!(error.contains(why), "{error}");
            assert!(!home.platform().exists() && !home.join(SCRATCH).exists());
        };
        // Somebody has it open, though they do nothing: a server of 1.x.
        let (_folder, home) = put(&bytes);
        let other = Connection::open(&home.first).unwrap();
        other.pragma_update(None, "journal_mode", "WAL").unwrap();
        other
            .query_row("SELECT count(*) FROM users", [], |_| Ok(()))
            .unwrap();
        refused(&home, "open in another process");
        // It has something that nobody knows.
        other.execute_batch("CREATE TABLE notes (x)").unwrap();
        drop(other);
        refused(&home, "table notes");
        let db = Connection::open(&home.first).unwrap();
        db.execute_batch("DROP TABLE notes").unwrap();
        drop(db);
        convert_if_needed(&home).unwrap();

        // Another database of 1.x beside an instance that is converted: which one is right is not for us to say.
        fs::write(&home.first, &bytes).unwrap();
        let error = format!("{:?}", convert_if_needed(&home).unwrap_err());
        assert!(error.contains("which of them is the right one"), "{error}");
        assert_eq!(fs::read(&home.first).unwrap(), bytes);

        // An instance that lost its platform.db is no new one.
        let (_folder, home) = put(b"");
        drop(open(&home));
        workspaces::create(
            &open(&home),
            &Actor::System,
            "casa",
            "Casa",
            crate::Language::English,
        )
        .unwrap();
        crate::db::remove(&home.platform()).unwrap();
        let error = home.open_platform().map(drop).unwrap_err();
        assert!(format!("{error:?}").contains("put it back from a backup"));
    }

    /// Everything in a folder, with what is in it.
    fn all_in(folder: &Path) -> BTreeSet<(PathBuf, Option<Vec<u8>>)> {
        let mut all = BTreeSet::new();
        for file in fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            // SQLite's own, and the lock, come with looking.
            let name = path.to_string_lossy().into_owned();
            if name.ends_with("-shm") || name.ends_with("-wal") || name.ends_with(".lock") {
                continue;
            }
            if path.is_dir() {
                all.extend(all_in(&path));
                all.insert((path, None));
            } else {
                let content = fs::read(&path).unwrap();
                all.insert((path, Some(content)));
            }
        }
        all
    }

    /// Of somebody who keeps the database in their home, with folders of their own that are called like ours.
    fn put_a_stranger(home: &Home, name: &str) {
        fs::create_dir_all(home.join(name).join("project")).unwrap();
        fs::write(home.join(name).join("project/thesis.txt"), "years of work").unwrap();
        fs::write(home.join(name).join("unfinished"), "").unwrap();
    }

    #[test]
    fn a_folder_of_somebody_else_stops_the_conversion_and_stays() {
        let (_, bytes) = released().pop().unwrap();
        for name in ["workspaces", SCRATCH] {
            let (_folder, home) = put(&bytes);
            put_a_stranger(&home, name);
            let before = all_in(&home.folder());
            let error = format!("{:?}", convert_if_needed(&home).unwrap_err());
            assert!(error.contains(name) && error.contains("move it"), "{error}");
            assert_eq!(all_in(&home.folder()), before, "{name}");
            // Out of the way, it goes on.
            fs::rename(home.join(name), home.join("mine")).unwrap();
            convert_if_needed(&home).unwrap();
            assert!(home.join("mine/project/thesis.txt").exists());
        }
        // An empty one is nobody's loss.
        let (_folder, home) = put(&bytes);
        fs::create_dir(home.workspaces()).unwrap();
        convert_if_needed(&home).unwrap();
        // What is there later under the name of the scratch folder is not deleted with it.
        fs::remove_dir_all(home.join(SCRATCH)).unwrap();
        put_a_stranger(&home, SCRATCH);
        forget(&home).unwrap();
        assert!(!home.join("feedme.v1.db").exists());
        assert!(home.join(SCRATCH).join("project/thesis.txt").exists());
    }

    #[test]
    fn a_new_instance_does_not_move_in_with_somebody_else() {
        let (_folder, home) = put(b"");
        put_a_stranger(&home, "workspaces");
        let before = all_in(&home.folder());
        let about = fs::metadata(home.workspaces()).unwrap().permissions();
        let error = App::open(Config::new(&home.first)).map(drop).unwrap_err();
        assert!(format!("{error:?}").contains("move it"), "{error:?}");
        assert_eq!(all_in(&home.folder()), before);
        assert_eq!(
            fs::metadata(home.workspaces()).unwrap().permissions(),
            about
        );
    }

    #[test]
    fn going_back_leaves_what_is_somebody_else_s() {
        let (_, bytes) = released().pop().unwrap();
        let (_folder, home) = put(&bytes);
        convert_if_needed(&home).unwrap();
        put_a_stranger(&home, "undo.tmp");
        let before = all_in(&home.folder());
        assert!(undo(&home).is_err());
        assert_eq!(all_in(&home.folder()), before);
        fs::rename(home.join("undo.tmp"), home.join("mine")).unwrap();
        // In the place of the text that we left.
        let note = fs::read(&home.first).unwrap();
        fs::write(&home.first, "a shopping list").unwrap();
        assert!(undo(&home).is_err());
        assert_eq!(fs::read(&home.first).unwrap(), b"a shopping list");
        fs::write(&home.first, note).unwrap();
        // One that is called like where it puts what 2.x had: it takes another.
        put_a_stranger(&home, "undone");
        undo(&home).unwrap();
        assert!(!home.join("undone/platform.db").exists());
        assert!(home.join("undone/project/thesis.txt").exists());
        assert!(home.join("undone-2/platform.db").exists());
        assert!(home.join("undone-2/workspaces").exists());
    }

    #[test]
    fn every_name_that_is_given_is_known_again() {
        let folder = tempfile::tempdir().unwrap();
        for name in [
            "feedme.db",
            ".feedme.db",
            "a.v1.db",
            "no suffix",
            "a.b-c.sqlite",
        ] {
            for _ in 0..3 {
                let given = free_name(&folder.path().join(name));
                check_kept_as(&given).unwrap();
                fs::write(folder.path().join(given), "").unwrap();
            }
        }
    }

    #[test]
    fn a_trial_changes_nothing_and_what_is_left_goes_when_it_is_asked_for() {
        let (_, bytes) = released().pop().unwrap();
        let (_folder, home) = put(&bytes);
        let names = || -> BTreeSet<_> {
            let files = fs::read_dir(home.folder()).unwrap();
            files.map(|file| file.unwrap().file_name()).collect()
        };
        let before = names();
        let report = check(&home.first).unwrap();
        assert_eq!(report.workspaces, 2);
        assert!(
            report
                .rows
                .iter()
                // Empty once a server of 1.2 read the older texts.
                .all(|(table, rows)| *rows > 0
                    || *table == "card_mentions_pending"
                    || panic!("{table}"))
        );
        // SQLite's own, for who reads, may stay.
        let new: Vec<_> = names().difference(&before).cloned().collect();
        assert!(
            new.iter()
                .all(|name| name.to_string_lossy().ends_with("-shm")
                    || name.to_string_lossy().ends_with("-wal")),
            "{new:?}"
        );
        assert_eq!(fs::read(&home.first).unwrap(), bytes);

        convert_if_needed(&home).unwrap();
        assert_eq!(names_of(&forgettable(&home).unwrap().ours).len(), 2);
        forget(&home).unwrap();
        assert!(forgettable(&home).unwrap().ours.is_empty());
        convert_if_needed(&home).unwrap();
        // Going back does not need them.
        undo(&home).unwrap();
        assert!(is_database(&home.first).unwrap());
    }

    fn names_of(found: &[(PathBuf, u64)]) -> Vec<String> {
        let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
        found
            .iter()
            .inspect(|(path, bytes)| assert!(*bytes > 0 || path.is_dir(), "{path:?}"))
            .map(|(path, _)| name(path))
            .collect()
    }

    #[test]
    fn all_that_going_there_and_back_left_is_forgotten_and_nothing_of_anybody_else_s() {
        let (_, bytes) = released().pop().unwrap();
        let (_folder, home) = put(&bytes);
        for _ in 0..2 {
            convert_if_needed(&home).unwrap();
            undo(&home).unwrap();
        }
        // While it is a feedme 1, what is there may be needed.
        let refused = format!("{:?}", forgettable(&home).unwrap_err());
        assert!(refused.contains("in use"), "{refused}");
        convert_if_needed(&home).unwrap();

        // Somebody's own: a copy of the same database, another one, a text, a folder, a database that only a folder
        // of somebody else's names.
        fs::write(home.join("feedme.v1-7.db"), &bytes).unwrap();
        create(&home.join("feedme.v1-8.db")).unwrap();
        fs::write(home.join("feedme.v1-9.db"), "mine").unwrap();
        fs::write(home.join("feedme.v1-old.db"), "mine").unwrap();
        fs::create_dir(home.join("undone-7")).unwrap();
        fs::copy(
            home.join("undone/platform.db"),
            home.join("undone-7/platform.db"),
        )
        .unwrap();

        let left = forgettable(&home).unwrap();
        let databases = ["feedme.v1-2.db", "feedme.v1-3.db", "feedme.v1.db"];
        let folders = ["undone", "undone-2", SCRATCH];
        assert_eq!(names_of(&left.ours), [databases, folders].concat());
        let others = [
            "undone-7",
            "feedme.v1-7.db",
            "feedme.v1-8.db",
            "feedme.v1-9.db",
        ];
        assert_eq!(names_of(&left.others), others);
        forget(&home).unwrap();
        let left = forgettable(&home).unwrap();
        assert!(left.ours.is_empty());
        assert_eq!(names_of(&left.others), others);
        assert!(home.join("feedme.v1-old.db").exists());
        drop(open(&home));
        undo(&home).unwrap();
    }

    /// The name alone proves nothing: with a `platform.db` from a backup, it is another instance's.
    #[test]
    fn a_database_that_another_instance_left_is_not_forgotten() {
        let mut all = released();
        let (_folder, home) = put(&all.pop().unwrap().1);
        convert_if_needed(&home).unwrap();
        let other = all.pop().unwrap().1;
        fs::write(home.join("feedme.v1.db"), &other).unwrap();
        let left = forgettable(&home).unwrap();
        assert_eq!(names_of(&left.others), ["feedme.v1.db"]);
        forget(&home).unwrap();
        assert_eq!(fs::read(home.join("feedme.v1.db")).unwrap(), other);
    }

    #[test]
    fn an_instance_with_no_workspaces_goes_back_like_any_other() {
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(&folder.path().join("feedme.db"));
        let refused = format!("{:?}", undo(&home).unwrap_err());
        assert!(refused.contains("nothing to go back from"), "{refused}");
        drop(open(&home));
        let report = undo(&home).unwrap();
        assert_eq!(report.workspaces, 0);
        assert!(!home.join(undo::SCRATCH).exists() && !home.platform().exists());
        convert_if_needed(&home).unwrap();
        assert!(!home.has_workspaces());
    }

    /// A row that is lost, changed, doubled or in another's file is found.
    #[test]
    fn a_conversion_that_goes_wrong_is_noticed() {
        let (_, bytes) = released().pop().unwrap();
        type Sabotage<'a> = &'a dyn Fn(&WriteTx, &str) -> Result<()>;
        let sabotages: [Sabotage; 3] = [
            &|tx, _| {
                Ok(tx.execute_batch(
                    "DELETE FROM card_comments WHERE id = (SELECT min(id) FROM card_comments)",
                )?)
            },
            &|tx, _| Ok(tx.execute_batch("UPDATE page_versions SET body = body || ' '")?),
            &|tx, _| Ok(tx.execute_batch("UPDATE boards SET project_id = 'another'")?),
        ];
        let columns = tables::columns_of_first().unwrap();
        for sabotage in sabotages {
            let (_folder, home) = put(&bytes);
            let app = open(&home);
            let old = Connection::open(home.join(SCRATCH).join("copy.db")).unwrap();
            let before = tables::tally_first(&old, &columns, true).unwrap();
            let casa = workspaces::get(&app, &Actor::System, "casa")
                .unwrap()
                .workspace
                .id;
            let compare = || {
                let mut after = Tallies::new();
                app.platform_read(|db| tables::tally_platform(&mut after, db, &columns, true))?;
                for id in app.platform_read(|db| {
                    query_all(db, "SELECT id FROM workspaces", [], |row| {
                        row.get::<_, String>(0)
                    })
                })? {
                    app.upkeep_read(&id, |db| {
                        tables::tally_workspace(&mut after, db, &id, &columns, true)
                    })?;
                }
                tables::check_same(&before, &after)
            };
            compare().unwrap();
            app.upkeep_write(&casa, |tx| sabotage(tx, &casa)).unwrap();
            compare().unwrap_err();
        }
    }

    /// The conversion gives each workspace the project that the migration gives one of 2.x, and 1.x has no place for more.
    #[test]
    fn a_workspace_of_1x_gets_one_project_and_goes_back_with_no_more() {
        let (_, bytes) = released().pop().unwrap();
        let (_folder, home) = put(&bytes);
        let app = App::open(Config::new(home.first.clone())).unwrap();
        let slugs: Vec<String> = app
            .platform_read(|db| query_all(db, "SELECT slug FROM workspaces", [], |row| row.get(0)))
            .unwrap();
        for slug in &slugs {
            let there = projects::list(&app, &Actor::System, slug, false).unwrap();
            assert_eq!(there.len(), 1, "{slug}");
            assert_eq!(&there[0].slug, slug);
            let prefixes = app.read(&Actor::System, slug, Role::Viewer, |db, _| {
                let sql = "SELECT count(*) FROM cards WHERE substr(key, 1, instr(key, '-') - 1)
                           NOT IN (SELECT prefix FROM card_prefixes)";
                Ok(db.query_row(sql, [], |row| row.get::<_, i64>(0))?)
            });
            assert_eq!(prefixes.unwrap(), 0, "{slug}");
        }
        // Even an archived one is one more.
        let new = NewProject {
            name: "Second".into(),
            ..NewProject::default()
        };
        let second = projects::create(&app, &Actor::System, &slugs[0], new).unwrap();
        let archive = ProjectPatch {
            archived: Some(true),
            ..ProjectPatch::default()
        };
        projects::update(&app, &Actor::System, &slugs[0], &second.id, archive).unwrap();
        drop(app);
        let before = everything(&home);
        let refused = format!("{:?}", undo(&home).unwrap_err());
        assert!(refused.contains("second project"), "{refused}");
        assert!(!is_database(&home.first).unwrap());
        assert_eq!(everything(&home), before);
    }

    /// Without canvases going back is as it was, tables and all, and with one it is refused before anything is done.
    #[test]
    fn canvases_have_no_place_in_1x() {
        let (_, bytes) = released().pop().unwrap();
        let (_folder, home) = put(&bytes);
        let app = App::open(Config::new(home.first.clone())).unwrap();
        let new = NewCanvas {
            name: "Home".into(),
            ..NewCanvas::default()
        };
        canvas::create(&app, &Actor::System, "casa", new).unwrap();
        drop(app);
        let before = everything(&home);
        let refused = format!("{:?}", undo(&home).unwrap_err());
        assert!(refused.contains("the canvases of a workspace"), "{refused}");
        assert!(!is_database(&home.first).unwrap());
        assert_eq!(everything(&home), before);
    }
}
