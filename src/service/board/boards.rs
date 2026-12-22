//! Boards, their columns, and the prefix of the workspace's card keys.

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Kind, Place, Siblings, open};
use crate::page::{Page, PageRequest};
use crate::service::access::{Access, Actor, Role};
use crate::service::events::NewEvent;
use crate::service::{check_text, new_id, query_all};
use crate::time::Timestamp;
use crate::{App, Error, Result};

const NAME_MAX: usize = 60;

#[derive(Debug, Clone, Serialize)]
pub struct Board {
    pub id: String,
    pub name: String,
    pub columns: Vec<Column>,
    pub created_at: Timestamp,
    #[serde(skip)]
    position: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Column {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// The cards in it that are not archived.
    pub cards: i64,
    #[serde(skip)]
    pub(super) board_id: String,
    #[serde(skip)]
    position: i64,
}

const COLUMN: &str = "
    SELECT col.id, col.name, col.kind, col.board_id, col.position,
           (SELECT count(*) FROM cards c WHERE c.column_id = col.id AND c.archived_at IS NULL)
    FROM board_columns col JOIN boards bo ON bo.id = col.board_id";

fn column_from_row(row: &rusqlite::Row) -> rusqlite::Result<Column> {
    Ok(Column {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        board_id: row.get(3)?,
        position: row.get(4)?,
        cards: row.get(5)?,
    })
}

fn load(
    connection: &Connection,
    access: &Access,
    condition: &str,
    params: (Option<&str>, Option<i64>, i64),
) -> Result<Vec<Board>> {
    let mut boards = query_all(
        connection,
        &format!(
            "SELECT id, name, position, created_at FROM boards
             WHERE workspace_id = ?1 AND {condition}
               AND (?3 IS NULL OR position > ?3)
             ORDER BY id = ?2 DESC, position LIMIT ?4"
        ),
        (&access.workspace.id, params.0, params.1, params.2),
        |row| {
            Ok(Board {
                id: row.get(0)?,
                name: row.get(1)?,
                position: row.get(2)?,
                created_at: row.get(3)?,
                columns: Vec::new(),
            })
        },
    )?;
    for board in &mut boards {
        board.columns = query_all(
            connection,
            &format!("{COLUMN} WHERE col.board_id = ?1 ORDER BY col.position"),
            [&board.id],
            column_from_row,
        )?;
    }
    Ok(boards)
}

/// Finds a board by id or name; None is the workspace's first.
pub(super) fn find(
    connection: &Connection,
    access: &Access,
    reference: Option<&str>,
) -> Result<Board> {
    let condition = "(?2 IS NULL OR id = ?2 OR name = ?2)";
    load(connection, access, condition, (reference, None, 1))?
        .pop()
        .ok_or(Error::NotFound("board"))
}

/// Finds a column by name on this board, or by id anywhere in the workspace.
pub(super) fn find_column(
    connection: &Connection,
    access: &Access,
    board_id: &str,
    reference: &str,
) -> Result<Column> {
    connection
        .query_row(
            &format!(
                "{COLUMN} WHERE bo.workspace_id = ?1
                     AND (col.id = ?3 OR (col.board_id = ?2 AND col.name = ?3))
                 ORDER BY col.id = ?3 DESC LIMIT 1"
            ),
            (&access.workspace.id, board_id, reference),
            column_from_row,
        )
        .optional()?
        .ok_or(Error::NotFound("column"))
}

/// The board's first column of a kind. There always is one.
pub(super) fn first_column(connection: &Connection, board_id: &str, kind: Kind) -> Result<Column> {
    Ok(connection.query_row(
        &format!(
            "{COLUMN} WHERE col.board_id = ?1 AND col.kind = ?2 ORDER BY col.position LIMIT 1"
        ),
        (board_id, kind),
        column_from_row,
    )?)
}

/// Oldest first, which is also the order that `cards::list` goes through them.
pub fn list(app: &App, actor: &Actor, slug: &str, page: &PageRequest) -> Result<Page<Board>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let rows = load(
            connection,
            &access,
            "true",
            (None, page.after()?, page.fetch()),
        )?;
        Ok(Page::build(rows, page, |board| board.position))
    })
}

pub fn get(app: &App, actor: &Actor, slug: &str, board: Option<&str>) -> Result<Board> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        find(connection, &access, board)
    })
}

/// Creates a board with the three columns that a workspace's first one has, in its language.
pub fn create(app: &App, actor: &Actor, slug: &str, name: &str) -> Result<Board> {
    app.write(|tx| {
        let access = open(tx, actor, slug)?;
        let name = check_text("name", name, NAME_MAX)?;
        let (id, now) = (new_id(), Timestamp::now());
        tx.execute(
            "INSERT INTO boards (id, workspace_id, name, position, created_at)
             SELECT ?1, ?2, ?3, coalesce(max(position), 0) + 1, ?4
             FROM boards WHERE workspace_id = ?2",
            (&id, &access.workspace.id, &name, now),
        )
        .map_err(|error| Error::on_duplicate(error, "this workspace has a board with this name"))?;
        let columns: Vec<(i64, String, Kind)> = query_all(
            tx,
            "SELECT position, name, kind FROM default_columns WHERE language = ?1",
            [access.workspace.language],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        for (position, name, kind) in columns {
            tx.execute(
                "INSERT INTO board_columns (id, board_id, name, kind, position, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                (new_id(), &id, name, kind, position, now),
            )?;
        }
        tx.record(
            &access,
            NewEvent {
                verb: "created",
                subject_type: "board",
                subject_id: &id,
                payload: json!({ "name": name }),
            },
        )?;
        find(tx, &access, Some(&id))
    })
}

pub fn rename(app: &App, actor: &Actor, slug: &str, board: &str, name: &str) -> Result<Board> {
    app.write(|tx| {
        let access = open(tx, actor, slug)?;
        let board = find(tx, &access, Some(board))?;
        let name = check_text("name", name, NAME_MAX)?;
        if name == board.name {
            return Ok(board);
        }
        tx.execute(
            "UPDATE boards SET name = ?1 WHERE id = ?2",
            (&name, &board.id),
        )
        .map_err(|error| Error::on_duplicate(error, "this workspace has a board with this name"))?;
        tx.record(
            &access,
            NewEvent {
                verb: "renamed",
                subject_type: "board",
                subject_id: &board.id,
                payload: json!({ "from": board.name, "name": name }),
            },
        )?;
        Ok(Board { name, ..board })
    })
}

fn column_event<'a>(verb: &'a str, column: &'a Column, payload: Value) -> NewEvent<'a> {
    NewEvent {
        verb,
        subject_type: "column",
        subject_id: &column.id,
        payload,
    }
}

const COLUMN_TAKEN: &str = "this board has a column with this name";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewColumn {
    pub name: String,
    pub kind: Kind,
    /// `Bottom`, the last on the board, if None. `Before` and `After` take a column's id or name.
    pub place: Option<Place>,
}

/// The column that a place refers to.
fn anchor(
    connection: &Connection,
    access: &Access,
    board: &Board,
    place: &Place,
) -> Result<Option<String>> {
    match place {
        Place::Top | Place::Bottom => Ok(None),
        Place::Before(other) | Place::After(other) => {
            Ok(Some(find_column(connection, access, &board.id, other)?.id))
        }
    }
}

pub fn create_column(
    app: &App,
    actor: &Actor,
    slug: &str,
    board: &str,
    new: NewColumn,
) -> Result<Column> {
    app.write(|tx| {
        let access = open(tx, actor, slug)?;
        let board = find(tx, &access, Some(board))?;
        let place = new.place.unwrap_or(Place::Bottom);
        let anchor = anchor(tx, &access, &board, &place)?;
        let column = Column {
            id: new_id(),
            name: check_text("name", &new.name, NAME_MAX)?,
            kind: new.kind,
            cards: 0,
            position: Siblings::Columns(&board.id)
                .make_room(tx, &place, anchor.as_deref(), None)?
                .unwrap_or_default(),
            board_id: board.id,
        };
        tx.execute(
            "INSERT INTO board_columns (id, board_id, name, kind, position, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            (
                &column.id,
                &column.board_id,
                &column.name,
                column.kind,
                column.position,
                Timestamp::now(),
            ),
        )
        .map_err(|error| Error::on_duplicate(error, COLUMN_TAKEN))?;
        let payload = json!({ "name": column.name, "kind": column.kind, "board": board.name });
        tx.record(&access, column_event("created", &column, payload))?;
        Ok(column)
    })
}

/// The kind of a column is not here: it never changes.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnPatch {
    pub name: Option<String>,
    pub place: Option<Place>,
}

pub fn update_column(
    app: &App,
    actor: &Actor,
    slug: &str,
    board: &str,
    column: &str,
    patch: ColumnPatch,
) -> Result<Column> {
    app.write(|tx| {
        let access = open(tx, actor, slug)?;
        let board = find(tx, &access, Some(board))?;
        let mut column = column_of(tx, &access, &board, column)?;
        if let Some(name) = patch.name {
            let name = check_text("name", &name, NAME_MAX)?;
            if name != column.name {
                tx.execute(
                    "UPDATE board_columns SET name = ?1 WHERE id = ?2",
                    (&name, &column.id),
                )
                .map_err(|error| Error::on_duplicate(error, COLUMN_TAKEN))?;
                let payload = json!({ "from": column.name, "name": name, "board": board.name });
                tx.record(&access, column_event("renamed", &column, payload))?;
                column.name = name;
            }
        }
        if let Some(place) = patch.place {
            let anchor = anchor(tx, &access, &board, &place)?;
            let room = Siblings::Columns(&board.id).make_room(
                tx,
                &place,
                anchor.as_deref(),
                Some(column.position),
            )?;
            if let Some(position) = room {
                tx.execute(
                    "UPDATE board_columns SET position = ?1 WHERE id = ?2",
                    (position, &column.id),
                )?;
                let payload = json!({ "name": column.name, "board": board.name });
                tx.record(&access, column_event("reordered", &column, payload))?;
                column.position = position;
            }
        }
        Ok(column)
    })
}

/// `find_column`, but only on this board.
fn column_of(
    connection: &Connection,
    access: &Access,
    board: &Board,
    reference: &str,
) -> Result<Column> {
    let column = find_column(connection, access, &board.id, reference)?;
    if column.board_id == board.id {
        Ok(column)
    } else {
        Err(Error::NotFound("column"))
    }
}

pub fn delete_column(
    app: &App,
    actor: &Actor,
    slug: &str,
    board: &str,
    column: &str,
) -> Result<()> {
    app.write(|tx| {
        let access = open(tx, actor, slug)?;
        let board = find(tx, &access, Some(board))?;
        let column = column_of(tx, &access, &board, column)?;
        let used: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM cards WHERE column_id = ?1)",
            [&column.id],
            |row| row.get(0),
        )?;
        if used {
            return Err(Error::Conflict(
                "the column has cards, or archived ones: move them first".into(),
            ));
        }
        if !board
            .columns
            .iter()
            .any(|other| other.kind == column.kind && other.id != column.id)
        {
            return Err(Error::Conflict(format!(
                "a board needs a column of each kind, and this is the last {} one",
                column.kind.as_str()
            )));
        }
        tx.execute("DELETE FROM board_columns WHERE id = ?1", [&column.id])?;
        let payload = json!({ "name": column.name, "board": board.name });
        tx.record(&access, column_event("deleted", &column, payload))?;
        Ok(())
    })
}

/// The prefix that new cards get.
pub fn card_prefix(app: &App, actor: &Actor, slug: &str) -> Result<String> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        read_prefix(connection, &access)
    })
}

fn read_prefix(connection: &Connection, access: &Access) -> Result<String> {
    Ok(connection.query_row(
        "SELECT card_prefix FROM board_settings WHERE workspace_id = ?1",
        [&access.workspace.id],
        |row| row.get(0),
    )?)
}

/// Changes the prefix of the cards created from now on. Numbering goes on, and existing cards keep
/// their keys, since commits and messages refer to them.
pub fn set_card_prefix(app: &App, actor: &Actor, slug: &str, prefix: &str) -> Result<String> {
    app.write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Admin)?;
        let prefix = prefix.trim().to_ascii_uppercase();
        let valid = prefix.starts_with(|c: char| c.is_ascii_uppercase())
            && prefix
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            && prefix.len() <= 6;
        if !valid {
            return Err(Error::invalid(
                "prefix",
                "use 1 to 6 letters or digits, starting with a letter",
            ));
        }
        let from = read_prefix(tx, &access)?;
        if prefix != from {
            tx.execute(
                "UPDATE board_settings SET card_prefix = ?1 WHERE workspace_id = ?2",
                (&prefix, &access.workspace.id),
            )?;
            tx.record(
                &access,
                NewEvent {
                    verb: "card_prefix_changed",
                    subject_type: "workspace",
                    subject_id: &access.workspace.id,
                    payload: json!({ "from": from, "prefix": prefix }),
                },
            )?;
        }
        Ok(prefix)
    })
}
