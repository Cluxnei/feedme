//! Boards, their columns, and the prefix of the workspace's card keys.
//!
//! Boards and columns are changed by agents that are members, whose daily work it is, and by people
//! who are admins (`may_manage`). Every surface gets this rule from here.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Kind, Place, Siblings, change_as, defaults};
use crate::db::WriteTx;
use crate::page::{Page, PageRequest};
use crate::service::access::{Access, Actor, Role};
use crate::service::events::NewEvent;
use crate::service::workspaces::Workspace;
use crate::service::{check_text, new_id, query_all};
use crate::time::Timestamp;
use crate::{App, Error, Language, Result};

pub const NAME_MAX: usize = 60;

#[derive(Debug, Clone, Serialize)]
pub struct Board {
    pub id: String,
    pub name: String,
    pub columns: Vec<Column>,
    /// Set while it is archived: out of the lists, and none of its cards is ready.
    pub archived_at: Option<Timestamp>,
    pub created_at: Timestamp,
    #[serde(skip)]
    position: i64,
}

/// Why a board or a column stays as it is. Typed, so that each surface can say in its own words what
/// to do about it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("this workspace has a board with this name, or an archived one")]
    BoardNameTaken,
    #[error("this board has a column with this name")]
    ColumnNameTaken,
    #[error("the column has {cards} cards and {archived} archived ones: move them first")]
    ColumnHasCards { cards: i64, archived: i64 },
    #[error("a board needs a column of each kind, and this is the last {} one", .0.as_str())]
    LastOfKind(Kind),
    #[error("a workspace needs a board, and this is the only one that is not archived")]
    OnlyBoard,
    /// The keys of the cards.
    #[error("agents are working on {}", .0.join(", "))]
    CardsClaimed(Vec<String>),
    #[error("the board is archived")]
    BoardArchived,
}

impl Refusal {
    /// For `Error::reason`: which one it is, without what it says of the board.
    pub fn name(&self) -> &'static str {
        match self {
            Self::BoardNameTaken => "board_name_taken",
            Self::ColumnNameTaken => "column_name_taken",
            Self::ColumnHasCards { .. } => "column_has_cards",
            Self::LastOfKind(_) => "last_column_of_kind",
            Self::OnlyBoard => "only_board",
            Self::CardsClaimed(_) => "cards_claimed",
            Self::BoardArchived => "board_archived",
        }
    }
}

/// Whether the actor of `access` may change boards and columns.
pub fn may_manage(access: &Access) -> bool {
    access.role >= needed(&access.actor)
}

fn needed(actor: &Actor) -> Role {
    match actor {
        Actor::User { .. } => Role::Admin,
        Actor::Agent { .. } | Actor::System => Role::Member,
    }
}

/// `change`, for boards and columns.
fn change_layout<T>(
    app: &App,
    actor: &Actor,
    slug: &str,
    f: impl FnOnce(&WriteTx, &Access) -> Result<T>,
) -> Result<T> {
    change_as(app, actor, slug, needed(actor), f)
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
            "SELECT id, name, position, created_at, archived_at FROM boards
             WHERE project_id = ?1 AND {condition}
               AND (?3 IS NULL OR position > ?3)
             ORDER BY id = ?2 DESC, position LIMIT ?4"
        ),
        (access.project_id(), params.0, params.1, params.2),
        |row| {
            Ok(Board {
                id: row.get(0)?,
                name: row.get(1)?,
                position: row.get(2)?,
                created_at: row.get(3)?,
                archived_at: row.get(4)?,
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

/// Finds a board by id or name; None is the workspace's first. An archived one
/// has to be asked for.
pub(super) fn find(
    connection: &Connection,
    access: &Access,
    reference: Option<&str>,
) -> Result<Board> {
    let condition = "iif(?2 IS NULL, archived_at IS NULL, id = ?2 OR name = ?2)";
    load(connection, access, condition, (reference, None, 1))?
        .pop()
        .ok_or(Error::NotFound("board"))
}

/// `find`, for what an archived board does not take.
pub(super) fn find_open(
    connection: &Connection,
    access: &Access,
    reference: Option<&str>,
) -> Result<Board> {
    let board = find(connection, access, reference)?;
    match board.archived_at {
        None => Ok(board),
        Some(_) => Err(Refusal::BoardArchived.into()),
    }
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
                "{COLUMN} WHERE bo.project_id = ?1
                     AND (col.id = ?3 OR (col.board_id = ?2 AND col.name = ?3))
                 ORDER BY col.id = ?3 DESC LIMIT 1"
            ),
            (access.project_id(), board_id, reference),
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

/// Oldest first, which is also the order that `cards::list` goes through them. With `archived`, the
/// archived ones instead.
pub fn list(
    app: &App,
    actor: &Actor,
    slug: &str,
    archived: bool,
    page: &PageRequest,
) -> Result<Page<Board>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let rows = load(
            connection,
            access,
            if archived {
                "archived_at IS NOT NULL"
            } else {
                "archived_at IS NULL"
            },
            (None, page.after()?, page.fetch()),
        )?;
        Ok(Page::build(rows, page, |board| board.position))
    })
}

/// What the columns of the workspace are for, by their names, which is how events tell of them. One name that is of two
/// kinds, on two boards, tells nothing, and is not there.
pub fn kinds(app: &App, actor: &Actor, slug: &str) -> Result<HashMap<String, Kind>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let columns = query_all(
            connection,
            "SELECT col.name, min(col.kind)
             FROM board_columns col JOIN boards bo ON bo.id = col.board_id
             WHERE bo.project_id = ?1 GROUP BY col.name HAVING count(DISTINCT col.kind) = 1",
            [access.project_id()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(columns.into_iter().collect())
    })
}

pub fn get(app: &App, actor: &Actor, slug: &str, board: Option<&str>) -> Result<Board> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        find(connection, access, board)
    })
}

/// Creates a board with the three columns that a workspace's first one has, in its language.
pub fn create(app: &App, actor: &Actor, slug: &str, name: &str) -> Result<Board> {
    change_layout(app, actor, slug, |tx, access| {
        let name = check_text("name", name, NAME_MAX)?;
        let (id, now) = (new_id(), Timestamp::now());
        tx.execute(
            "INSERT INTO boards (id, project_id, name, position, created_at)
             SELECT ?1, ?2, ?3, coalesce(max(position), 0) + 1, ?4
             FROM boards WHERE project_id = ?2",
            (&id, access.project_id(), &name, now),
        )
        .map_err(|error| taken(error, Refusal::BoardNameTaken))?;
        add_columns(tx, &id, access.workspace.language, now)?;
        tx.record(
            access,
            NewEvent {
                verb: "created",
                subject_type: "board",
                subject_id: &id,
                payload: json!({ "name": name }),
            },
        )?;
        find(tx, access, Some(&id))
    })
}

fn add_columns(tx: &Connection, board: &str, language: Language, now: Timestamp) -> Result<()> {
    for (position, (name, kind)) in (1i64..).zip(defaults::columns(language)) {
        tx.execute(
            "INSERT INTO board_columns (id, board_id, name, kind, position, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            (new_id(), board, name, kind, position, now),
        )?;
    }
    Ok(())
}

/// What a new workspace starts with: a prefix for its cards, and one board.
pub(in crate::service) fn begin(tx: &Connection, workspace: &Workspace) -> Result<()> {
    tx.execute(
        "INSERT INTO board_settings (project_id, card_prefix) VALUES (?1, ?2)",
        (&workspace.id, first_prefix(&workspace.slug)),
    )?;
    let id = new_id();
    tx.execute(
        "INSERT INTO boards (id, project_id, name, position, created_at)
         VALUES (?1, ?2, ?3, 1, ?4)",
        (
            &id,
            &workspace.id,
            defaults::board(workspace.language),
            workspace.created_at,
        ),
    )?;
    add_columns(tx, &id, workspace.language, workspace.created_at)
}

/// The first three letters or digits of the slug, starting with a letter: CAS for casa.
fn first_prefix(slug: &str) -> String {
    let digit = slug.starts_with(|c: char| c.is_ascii_digit());
    let letters = slug.chars().filter(|c| c.is_ascii_alphanumeric());
    let all = digit.then_some('C').into_iter().chain(letters);
    all.take(3).collect::<String>().to_ascii_uppercase()
}

/// Turns a UNIQUE violation into `refusal`; leaves other errors alone.
fn taken(error: rusqlite::Error, refusal: Refusal) -> Error {
    match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::ConstraintViolation) => refusal.into(),
        _ => error.into(),
    }
}

/// Archives a board, or brings it back. It keeps its columns and cards, which can still be read,
/// commented on and moved to another board, but takes no new ones, and none of them is ready.
///
/// Refused while an agent holds one of its cards, and for the only board there is.
pub fn set_archived(
    app: &App,
    actor: &Actor,
    slug: &str,
    board: &str,
    archived: bool,
) -> Result<Board> {
    change_layout(app, actor, slug, |tx, access| {
        let board = find(tx, access, Some(board))?;
        if archived == board.archived_at.is_some() {
            return Ok(board);
        }
        let now = Timestamp::now();
        if archived {
            let others: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM boards
                 WHERE project_id = ?1 AND id <> ?2 AND archived_at IS NULL)",
                (access.project_id(), &board.id),
                |row| row.get(0),
            )?;
            if !others {
                return Err(Refusal::OnlyBoard.into());
            }
            let claimed = query_all(
                tx,
                "SELECT c.key FROM card_claims cl JOIN cards c ON c.id = cl.card_id
                 JOIN board_columns col ON col.id = c.column_id
                 WHERE col.board_id = ?1 AND cl.expires_at > ?2 ORDER BY col.position, c.position",
                (&board.id, now),
                |row| row.get(0),
            )?;
            if !claimed.is_empty() {
                return Err(Refusal::CardsClaimed(claimed).into());
            }
        }
        let archived_at = archived.then_some(now);
        tx.execute(
            "UPDATE boards SET archived_at = ?1 WHERE id = ?2",
            (archived_at, &board.id),
        )?;
        tx.record(
            access,
            NewEvent {
                verb: if archived { "archived" } else { "restored" },
                subject_type: "board",
                subject_id: &board.id,
                payload: json!({ "name": board.name }),
            },
        )?;
        Ok(Board {
            archived_at,
            ..board
        })
    })
}

pub fn rename(app: &App, actor: &Actor, slug: &str, board: &str, name: &str) -> Result<Board> {
    change_layout(app, actor, slug, |tx, access| {
        let board = find_open(tx, access, Some(board))?;
        let name = check_text("name", name, NAME_MAX)?;
        if name == board.name {
            return Ok(board);
        }
        tx.execute(
            "UPDATE boards SET name = ?1 WHERE id = ?2",
            (&name, &board.id),
        )
        .map_err(|error| taken(error, Refusal::BoardNameTaken))?;
        tx.record(
            access,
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
    change_layout(app, actor, slug, |tx, access| {
        let board = find_open(tx, access, Some(board))?;
        let place = new.place.unwrap_or(Place::Bottom);
        let anchor = anchor(tx, access, &board, &place)?;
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
        .map_err(|error| taken(error, Refusal::ColumnNameTaken))?;
        let payload = json!({ "name": column.name, "kind": column.kind, "board": board.name });
        tx.record(access, column_event("created", &column, payload))?;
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
    change_layout(app, actor, slug, |tx, access| {
        let board = find_open(tx, access, Some(board))?;
        let mut column = column_of(tx, access, &board, column)?;
        if let Some(name) = patch.name {
            let name = check_text("name", &name, NAME_MAX)?;
            if name != column.name {
                tx.execute(
                    "UPDATE board_columns SET name = ?1 WHERE id = ?2",
                    (&name, &column.id),
                )
                .map_err(|error| taken(error, Refusal::ColumnNameTaken))?;
                let payload = json!({ "from": column.name, "name": name, "board": board.name });
                tx.record(access, column_event("renamed", &column, payload))?;
                column.name = name;
            }
        }
        if let Some(place) = patch.place {
            let anchor = anchor(tx, access, &board, &place)?;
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
                tx.record(access, column_event("reordered", &column, payload))?;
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
    change_layout(app, actor, slug, |tx, access| {
        let board = find_open(tx, access, Some(board))?;
        let column = column_of(tx, access, &board, column)?;
        let all: i64 = tx.query_row(
            "SELECT count(*) FROM cards WHERE column_id = ?1",
            [&column.id],
            |row| row.get(0),
        )?;
        if all > 0 {
            return Err(Refusal::ColumnHasCards {
                cards: column.cards,
                archived: all - column.cards,
            }
            .into());
        }
        if !board
            .columns
            .iter()
            .any(|other| other.kind == column.kind && other.id != column.id)
        {
            return Err(Refusal::LastOfKind(column.kind).into());
        }
        tx.execute("DELETE FROM board_columns WHERE id = ?1", [&column.id])?;
        let payload = json!({ "name": column.name, "board": board.name });
        tx.record(access, column_event("deleted", &column, payload))?;
        Ok(())
    })
}

/// The prefix that new cards get.
pub fn card_prefix(app: &App, actor: &Actor, slug: &str) -> Result<String> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        read_prefix(connection, access)
    })
}

fn read_prefix(connection: &Connection, access: &Access) -> Result<String> {
    Ok(connection.query_row(
        "SELECT card_prefix FROM board_settings WHERE project_id = ?1",
        [access.project_id()],
        |row| row.get(0),
    )?)
}

/// Changes the prefix of the cards created from now on. Numbering goes on, and existing cards keep
/// their keys, since commits and messages refer to them.
pub fn set_card_prefix(app: &App, actor: &Actor, slug: &str, prefix: &str) -> Result<String> {
    app.write(actor, slug, Role::Admin, |tx, access| {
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
        let from = read_prefix(tx, access)?;
        if prefix != from {
            tx.execute(
                "UPDATE board_settings SET card_prefix = ?1 WHERE project_id = ?2",
                (&prefix, access.project_id()),
            )?;
            tx.record(
                access,
                NewEvent {
                    verb: "card_prefix_changed",
                    subject_type: "workspace",
                    subject_id: access.project_id(),
                    payload: json!({ "from": from, "prefix": prefix }),
                },
            )?;
        }
        Ok(prefix)
    })
}

#[cfg(test)]
mod tests {
    use super::{COLUMN, first_prefix};
    use crate::service::plan;

    #[test]
    fn a_new_workspace_gets_a_prefix_from_its_slug() {
        for (slug, prefix) in [
            ("casa", "CAS"),
            ("7-a", "C7A"),
            ("a_b-c", "ABC"),
            ("x", "X"),
            ("1", "C1"),
        ] {
            assert_eq!(first_prefix(slug), prefix);
        }
    }

    #[test]
    fn cards_are_counted_without_reading_them() {
        let plan = plan(&format!("{COLUMN} WHERE col.board_id = ?1"), ["b"]);
        assert!(plan.contains("c USING COVERING INDEX"), "{plan}");
    }
}
