//! Where each table of 1.x goes, and the proof that all of its rows did.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, Row};
use sha2::{Digest, Sha256};

use crate::db::FIRST;
use crate::service::query_all;
use crate::time::Timestamp;
use crate::{Error, Result};

/// What a table of 1.x becomes. Its columns keep their names, but for `workspace_id` in a workspace's file, which is
/// `project_id` there.
pub struct Moved {
    pub table: &'static str,
    pub to: To,
}

pub enum To {
    /// Whole, under the same name.
    Platform,
    /// The rows of each workspace to its file, under the same name: those for which this holds, `?1` being its id and
    /// `old` the database of 1.x.
    Workspace(&'static str),
    /// Those of a workspace to its file. Those of none, about accounts, to the platform's `account_events`.
    Events,
}

const OWN: &str = "workspace_id = ?1";
const OF_A_BOARD: &str = "board_id IN (SELECT id FROM old.boards WHERE workspace_id = ?1)";
const OF_A_CARD: &str = "card_id IN (SELECT id FROM old.cards WHERE workspace_id = ?1)";
const OF_A_PAGE: &str = "page_id IN (SELECT id FROM old.pages WHERE workspace_id = ?1)";

const fn moved(table: &'static str, to: To) -> Moved {
    Moved { table, to }
}

/// Every table of 1.x but `schema_migrations`. A new one is a line here, or a database that has it is not converted.
pub const MOVED: &[Moved] = &[
    moved("users", To::Platform),
    moved("workspaces", To::Platform),
    moved("memberships", To::Platform),
    moved("agents", To::Platform),
    moved("agent_tokens", To::Platform),
    moved("agent_codes", To::Platform),
    moved("sessions", To::Platform),
    moved("login_devices", To::Platform),
    moved("suspensions", To::Platform),
    moved("audit", To::Platform),
    moved("usage", To::Platform),
    moved("usage_storage", To::Platform),
    moved("reports", To::Platform),
    moved("usage_days", To::Platform),
    moved("database_status", To::Platform),
    moved("database_sizes", To::Platform),
    moved("overview_calls", To::Platform),
    moved("overview_times", To::Platform),
    moved("overview_agent_refusals", To::Platform),
    moved("overview_agent_clients", To::Platform),
    moved("overview_agent_steps", To::Platform),
    moved("overview_work", To::Platform),
    moved("overview_days", To::Platform),
    moved("overview_read", To::Platform),
    moved("file_refusals", To::Platform),
    moved("infected_files", To::Platform),
    moved("events", To::Events),
    moved("search_entries", To::Workspace(OWN)),
    moved("board_settings", To::Workspace(OWN)),
    moved("boards", To::Workspace(OWN)),
    moved("board_columns", To::Workspace(OF_A_BOARD)),
    moved("cards", To::Workspace(OWN)),
    moved("card_dependencies", To::Workspace(OF_A_CARD)),
    moved("card_claims", To::Workspace(OF_A_CARD)),
    moved("card_comments", To::Workspace(OF_A_CARD)),
    moved("card_mentions", To::Workspace(OWN)),
    moved("card_mentions_pending", To::Workspace(OWN)),
    moved("pages", To::Workspace(OWN)),
    moved("page_names", To::Workspace(OWN)),
    moved("page_versions", To::Workspace(OF_A_PAGE)),
    moved("page_labels", To::Workspace(OF_A_PAGE)),
    moved(
        "page_links",
        To::Workspace("source_id IN (SELECT id FROM old.pages WHERE workspace_id = ?1)"),
    ),
    moved("card_pages", To::Workspace(OF_A_CARD)),
    moved("attachments", To::Workspace(OWN)),
    moved("unattached_files", To::Workspace(OWN)),
];

/// The tables of 2.x that 1.x has nothing for, and that nothing is lost without.
pub const NEW_IN_PLATFORM: &[&str] = &["tasks", "settings"];
pub const NEW_IN_WORKSPACE: &[&str] = &[
    "meta",
    "actors",
    "applied_tasks",
    "projects",
    "card_prefixes",
    // `undo` refuses a workspace that has any.
    "canvases",
    "frames",
    "frame_versions",
    "frame_comments",
    "card_frames",
];

pub type Columns = BTreeMap<String, Vec<String>>;

/// Each table of a database with its columns. Not what SQLite and FTS5 keep for themselves.
pub fn columns(connection: &Connection) -> Result<Columns> {
    let mut tables = Columns::new();
    let rows: Vec<(String, String)> = query_all(
        connection,
        "SELECT m.name, c.name FROM main.sqlite_master m, pragma_table_info(m.name, 'main') c
         WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
           AND m.name NOT LIKE 'search\\_fts%' ESCAPE '\\' AND m.name NOT LIKE 'search\\_words%' ESCAPE '\\'
         ORDER BY m.name, c.cid",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    for (table, column) in rows {
        tables.entry(table).or_default().push(column);
    }
    Ok(tables)
}

/// Brings a database to the last schema of 1.x, as 1.x itself does. An empty one, too.
pub fn migrate_first(connection: &mut Connection) -> Result<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            name TEXT PRIMARY KEY, applied_at INTEGER NOT NULL
        ) STRICT",
    )?;
    for (name, sql) in FIRST {
        let tx = connection.transaction()?;
        let sql_applied = "SELECT EXISTS (SELECT 1 FROM schema_migrations WHERE name = ?1)";
        let applied: bool = tx.query_row(sql_applied, [name], |row| row.get(0))?;
        if !applied {
            tx.execute_batch(sql)
                .map_err(|error| Error::internal(anyhow::anyhow!("migration {name}: {error}")))?;
            tx.execute(
                "INSERT INTO schema_migrations (name, applied_at) VALUES (?1, ?2)",
                (name, Timestamp::now()),
            )?;
            tx.commit()?;
        }
    }
    Ok(())
}

/// The tables of the last 1.x, as its migrations make them.
pub fn columns_of_first() -> Result<Columns> {
    let mut empty = Connection::open_in_memory()?;
    migrate_first(&mut empty)?;
    let mut tables = columns(&empty)?;
    tables.remove("schema_migrations");
    Ok(tables)
}

/// Refuses a database that has anything which would be left behind, before anything is written.
pub fn check_known(old: &Connection) -> Result<()> {
    let refuse = |what: String| {
        Err(Error::internal(anyhow::anyhow!(
            "this version cannot convert the database, and has changed nothing: {what}"
        )))
    };
    let mut there = columns(old)?;
    if there.remove("schema_migrations").is_none() {
        return refuse("it is not one of feedme's, or has nothing in it".into());
    }
    let known: BTreeSet<&str> = FIRST.iter().map(|(name, _)| *name).collect();
    let applied: Vec<String> = query_all(old, "SELECT name FROM schema_migrations", [], |row| {
        row.get(0)
    })?;
    if let Some(later) = applied.iter().find(|name| !known.contains(name.as_str())) {
        return refuse(format!(
            "it is from a later 1.x, with the migration {later}"
        ));
    }
    let expected = columns_of_first()?;
    for (table, columns) in &there {
        let Some(known) = expected.get(table) else {
            return refuse(format!("it does not know the table {table}"));
        };
        if !MOVED.iter().any(|moved| moved.table == table) {
            return refuse(format!("it has no place for the table {table}"));
        }
        if let Some(column) = columns.iter().find(|column| !known.contains(column)) {
            return refuse(format!("it does not know the column {column} of {table}"));
        }
    }
    Ok(())
}

/// Takes away all triggers, and returns what makes them again: rows that move had their effects already.
pub fn take_triggers(connection: &Connection, keep: &[&str]) -> Result<Vec<String>> {
    let sql = "SELECT name, sql FROM main.sqlite_master WHERE type = 'trigger' ORDER BY name";
    let all: Vec<(String, String)> =
        query_all(connection, sql, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let mut taken = Vec::new();
    for (name, sql) in all {
        if !keep.contains(&name.as_str()) {
            connection.execute_batch(&format!("DROP TRIGGER main.{name}"))?;
            taken.push(sql);
        }
    }
    Ok(taken)
}

/// The columns of a table of 1.x as they are called in a workspace's file.
pub fn in_workspace(columns: &[String]) -> Vec<&str> {
    let renamed = columns.iter().map(|column| match column.as_str() {
        "workspace_id" => "project_id",
        other => other,
    });
    renamed.collect()
}

/// How many rows, and the sum of their hashes: the same for the same rows in any order, and from any number of files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub rows: u64,
    sum: [u64; 4],
}

impl Tally {
    fn add(&mut self, row: &Row, columns: usize) -> rusqlite::Result<()> {
        let mut hash = Sha256::new();
        for column in 0..columns {
            // With its type and length, so that nothing can stand for something else.
            let (kind, bytes): (u8, &[u8]) = match row.get_ref(column)? {
                ValueRef::Null => (0, &[]),
                ValueRef::Integer(value) => (1, &value.to_le_bytes()),
                ValueRef::Real(value) => (2, &value.to_le_bytes()),
                ValueRef::Text(value) => (3, value),
                ValueRef::Blob(value) => (4, value),
            };
            hash.update([kind]);
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
        let hash = hash.finalize();
        for (sum, part) in self.sum.iter_mut().zip(hash.as_chunks::<8>().0) {
            *sum = sum.wrapping_add(u64::from_le_bytes(*part));
        }
        self.rows += 1;
        Ok(())
    }

    /// Counts the rows of a query, whose columns are in the same order wherever they come from.
    pub fn count(&mut self, connection: &Connection, sql: &str) -> Result<()> {
        let mut statement = connection.prepare(sql)?;
        let columns = statement.column_count();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            self.add(row, columns)?;
        }
        Ok(())
    }
}

/// One tally for each table of 1.x.
pub type Tallies = BTreeMap<&'static str, Tally>;

/// The columns that are compared. Without the ids that going back numbers again, when `numbered` is false.
fn compared(table: &str, columns: &[String], numbered: bool) -> Vec<String> {
    let anew = match table {
        _ if numbered => "",
        "events" | "search_entries" => "id",
        // The id of an event. `undo` compares what comes after it.
        "overview_read" => "event_id",
        _ => "",
    };
    let kept = columns.iter().filter(|column| *column != anew);
    kept.cloned().collect()
}

/// Of a database of 1.x.
pub fn tally_first(old: &Connection, columns: &Columns, numbered: bool) -> Result<Tallies> {
    let mut tallies = Tallies::new();
    for Moved { table, .. } in MOVED {
        let list = compared(table, &columns[*table], numbered).join(", ");
        let tally = tallies.entry(table).or_default();
        tally.count(old, &format!("SELECT {list} FROM {table}"))?;
    }
    Ok(tallies)
}

/// Adds what a platform.db has, as 1.x would have it.
pub fn tally_platform(
    tallies: &mut Tallies,
    platform: &Connection,
    columns: &Columns,
    numbered: bool,
) -> Result<()> {
    for Moved { table, to } in MOVED {
        // Those of the workspaces too, which have no rows if there are none.
        let tally = tallies.entry(table).or_default();
        let list = compared(table, &columns[*table], numbered);
        let sql = match to {
            To::Platform => format!("SELECT {} FROM {table}", list.join(", ")),
            To::Events => {
                let list = list.join(", ").replace("workspace_id", "NULL");
                format!("SELECT {list} FROM account_events")
            }
            To::Workspace(_) => continue,
        };
        tally.count(platform, &sql)?;
    }
    Ok(())
}

/// Adds what a workspace's file has. A row that says it is another's is refused.
pub fn tally_workspace(
    tallies: &mut Tallies,
    file: &Connection,
    id: &str,
    columns: &Columns,
    numbered: bool,
) -> Result<()> {
    for Moved { table, to } in MOVED {
        if matches!(to, To::Platform) {
            continue;
        }
        let own = in_workspace(&columns[*table]);
        if own.contains(&"project_id") {
            let sql = format!("SELECT count(*) FROM {table} WHERE project_id IS NOT ?1");
            let strangers: i64 = file.query_row(&sql, [id], |row| row.get(0))?;
            if strangers > 0 {
                return Err(Error::internal(anyhow::anyhow!(
                    "{strangers} rows of {table} are in the file of the workspace {id} and not its own"
                )));
            }
        }
        let list = compared(table, &columns[*table], numbered);
        let sql = format!("SELECT {} FROM {table}", in_workspace(&list).join(", "));
        tallies.entry(table).or_default().count(file, &sql)?;
    }
    Ok(())
}

pub fn check_same(old: &Tallies, new: &Tallies) -> Result<()> {
    for Moved { table, .. } in MOVED {
        let (old, new) = (old[table], new[table]);
        if old != new {
            return Err(Error::internal(anyhow::anyhow!(
                "the rows of {table} are not the same after the conversion: {} before, {} after. Nothing was \
                 changed",
                old.rows,
                new.rows
            )));
        }
    }
    Ok(())
}

/// The search index that a file has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Index {
    None,
    /// `search_fts`, of 1.x.
    Texts,
    /// `search_words`.
    Words,
}

/// What SQLite itself can say of a file, and whether all that can be searched is in its index.
pub fn check_sound(connection: &Connection, name: &str, index: Index) -> Result<()> {
    let wrong = |what: String| Error::internal(anyhow::anyhow!("{name}: {what}"));
    let problems: Vec<String> = query_all(connection, "PRAGMA integrity_check(5)", [], |row| {
        row.get(0)
    })?;
    if problems != ["ok"] {
        return Err(wrong(problems.join("; ")));
    }
    let orphans: Vec<(String, Option<String>)> =
        query_all(connection, "PRAGMA foreign_key_check", [], |row| {
            Ok((row.get(0)?, row.get(2)?))
        })?;
    if let Some((table, parent)) = orphans.first() {
        let parent = parent.as_deref().unwrap_or("another table");
        return Err(wrong(format!(
            "{} rows of {table} and others name something that is not in {parent}",
            orphans.len()
        )));
    }
    let check = |sql: &str| {
        let checked = connection.execute(sql, []);
        checked.map_err(|error| wrong(format!("the search index: {error}")))
    };
    match index {
        Index::None => {}
        // Compares the index with the texts it is of.
        Index::Texts => {
            check("INSERT INTO search_fts (search_fts, rank) VALUES ('integrity-check', 1)")?;
        }
        Index::Words => {
            check("INSERT INTO search_words (search_words) VALUES ('integrity-check')")?;
            // It has no texts to compare: there has to be one row in it for each.
            let apart: i64 = connection.query_row(
                "SELECT (SELECT count(*) FROM search_entries WHERE id NOT IN (SELECT id FROM search_words_docsize))
                      + (SELECT count(*) FROM search_words_docsize WHERE id NOT IN (SELECT id FROM search_entries))",
                [],
                |row| row.get(0),
            )?;
            if apart > 0 {
                return Err(wrong(format!(
                    "the search index is wrong about {apart} entries"
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{PLATFORM, WORKSPACE};

    fn tables_of(schema: &crate::db::Schema) -> Columns {
        let mut empty = Connection::open_in_memory().unwrap();
        schema.apply(&mut empty, None).unwrap();
        let mut tables = columns(&empty).unwrap();
        tables.remove("schema_migrations");
        tables
    }

    /// Whoever adds a table or a column has to say here where it comes from, or goes back to.
    #[test]
    fn every_table_has_its_place_on_both_sides() {
        let first = columns_of_first().unwrap();
        let listed: BTreeSet<&str> = MOVED.iter().map(|moved| moved.table).collect();
        assert_eq!(
            first.keys().map(String::as_str).collect::<BTreeSet<_>>(),
            listed
        );

        let (mut platform, mut workspace) = (tables_of(&PLATFORM), tables_of(&WORKSPACE));
        let sorted = |mut columns: Vec<&str>| {
            columns.sort_unstable();
            columns.join(" ")
        };
        for Moved { table, to } in MOVED {
            let was = &first[*table];
            if matches!(to, To::Platform | To::Events) {
                let events = matches!(to, To::Events);
                let name = if events { "account_events" } else { table };
                let is = platform.remove(name).unwrap_or_else(|| panic!("no {name}"));
                let was = was.iter().map(String::as_str);
                let was = was.filter(|column| !(events && *column == "workspace_id"));
                // The one that there is more of.
                let is = is.iter().map(String::as_str);
                let is = is.filter(|column| !(*table == "workspaces" && *column == "state"));
                assert_eq!(sorted(is.collect()), sorted(was.collect()), "{name}");
            }
            if matches!(to, To::Workspace(_) | To::Events) {
                let is = workspace
                    .remove(*table)
                    .unwrap_or_else(|| panic!("no {table}"));
                let is = is.iter().map(String::as_str).collect();
                assert_eq!(sorted(is), sorted(in_workspace(was)), "{table}");
            }
        }
        assert!(
            platform
                .keys()
                .all(|name| NEW_IN_PLATFORM.contains(&name.as_str())),
            "{platform:?}"
        );
        assert!(
            workspace
                .keys()
                .all(|name| NEW_IN_WORKSPACE.contains(&name.as_str())),
            "{workspace:?}"
        );
    }

    #[test]
    fn a_tally_is_of_the_rows_and_not_of_their_order() {
        let db = Connection::open_in_memory().unwrap();
        let tally = |sql: &str| {
            let mut tally = Tally::default();
            tally.count(&db, sql).unwrap();
            tally
        };
        let rows = tally("VALUES (1, 'a'), (2, NULL)");
        assert_eq!(rows, tally("VALUES (2, NULL), (1, 'a')"));
        for other in [
            "VALUES (1, 'a')",
            "VALUES (1, 'a'), (2, '')",
            "VALUES (1, 'a'), ('2', NULL)",
            "VALUES (1, 'a'), (1, 'a')",
            "VALUES ('a', 1), (NULL, 2)",
        ] {
            assert_ne!(rows, tally(other), "{other}");
        }
    }

    #[test]
    fn what_would_be_left_behind_stops_the_conversion() {
        let make = |sql: &str| {
            let mut db = Connection::open_in_memory().unwrap();
            migrate_first(&mut db).unwrap();
            db.execute_batch(sql).unwrap();
            check_known(&db).map_err(|error| format!("{error:?}"))
        };
        make("").unwrap();
        for (sql, why) in [
            ("CREATE TABLE notes (x)", "table notes"),
            (
                "ALTER TABLE cards ADD COLUMN mood TEXT",
                "column mood of cards",
            ),
            (
                "INSERT INTO schema_migrations VALUES ('0999_later', 0)",
                "0999_later",
            ),
        ] {
            let error = make(sql).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
        let empty = Connection::open_in_memory().unwrap();
        assert!(check_known(&empty).is_err());
    }
}
