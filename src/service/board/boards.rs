//! Boards, their columns, and the prefix of the keys of a project's cards.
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
use crate::service::projects::{self, BoardChoice, ProjectRef, Projects, board_archived_at};
use crate::service::{check_text, new_id, query_all};
use crate::time::Timestamp;
use crate::{App, Error, Language, Result};

pub const NAME_MAX: usize = 60;

#[derive(Debug, Clone, Serialize)]
pub struct Board {
    pub id: String,
    pub name: String,
    pub project: ProjectRef,
    pub columns: Vec<Column>,
    /// Set while it is archived, itself or with its project: out of the lists, and none of its cards is ready.
    pub archived_at: Option<Timestamp>,
    pub created_at: Timestamp,
    #[serde(skip)]
    position: i64,
}

impl Board {
    fn choice(&self) -> BoardChoice {
        BoardChoice {
            id: self.id.clone(),
            name: self.name.clone(),
            project: self.project.slug.clone(),
        }
    }
}

/// Why a board or a column stays as it is. What concerns projects is `projects::Refusal`. Typed, so that each surface
/// can say in its own words what to do about it.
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

/// Whether the actor of `access` may change projects, boards and columns.
pub fn may_manage(access: &Access) -> bool {
    access.role >= needed(&access.actor)
}

fn needed(actor: &Actor) -> Role {
    match actor {
        Actor::User { .. } => Role::Admin,
        Actor::Agent { .. } | Actor::System => Role::Member,
    }
}

/// `change`, for projects, boards and columns.
pub(in crate::service) fn change_layout<T>(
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
    FROM board_columns col";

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

/// The boards for which `condition` holds, and whose project is `project` if there is one, by their places.
fn load(
    connection: &Connection,
    projects: &Projects,
    condition: &str,
    (project, reference, after, limit): (Option<&str>, Option<&str>, Option<i64>, i64),
) -> Result<Vec<Board>> {
    let mut boards = query_all(
        connection,
        &format!(
            "SELECT bo.id, bo.name, bo.position, bo.created_at, {}, bo.project_id FROM boards bo
             WHERE {condition} AND (?1 IS NULL OR bo.project_id = ?1) AND ?2 IS ?2
               AND (?3 IS NULL OR bo.position > ?3)
             ORDER BY bo.position LIMIT ?4",
            board_archived_at!()
        ),
        (project, reference, after, limit),
        |row| {
            Ok(Board {
                id: row.get(0)?,
                name: row.get(1)?,
                position: row.get(2)?,
                created_at: row.get(3)?,
                archived_at: row.get(4)?,
                project: projects.of_row(&row.get::<_, String>(5)?)?,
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

const OPEN: &str = concat!(board_archived_at!(), " IS NULL");

/// Those that something new can be put in, for who has to choose.
pub(super) fn choices(connection: &Connection, projects: &Projects) -> Result<Vec<BoardChoice>> {
    let boards = load(connection, projects, OPEN, (None, None, None, 50))?;
    Ok(boards.iter().map(Board::choice).collect())
}

/// The first board of a project, by its id, or of the workspace.
pub(super) fn first(
    connection: &Connection,
    projects: &Projects,
    project: Option<&str>,
) -> Result<Board> {
    load(connection, projects, OPEN, (project, None, None, 1))?
        .pop()
        .ok_or(Error::NotFound("board"))
}

/// Finds a board by id or name, archived or not, in `project` if it is given. Of several with the name, the one that is
/// not archived; it is not guessed which is meant if that leaves more than one.
pub(super) fn find(
    connection: &Connection,
    projects: &Projects,
    project: Option<&ProjectRef>,
    reference: &str,
) -> Result<Board> {
    let within = project.map(|project| project.id.as_str());
    if let Some(board) = load(
        connection,
        projects,
        "bo.id = ?2",
        (None, Some(reference), None, 1),
    )?
    .pop()
    {
        return match within.is_none_or(|within| within == board.project.id) {
            true => Ok(board),
            false => Err(projects::Refusal::Elsewhere {
                what: "board",
                project: board.project.slug,
            }
            .into()),
        };
    }
    let mut named = load(
        connection,
        projects,
        "bo.name = ?2",
        (within, Some(reference), None, 1000),
    )?;
    if named.iter().any(|board| board.archived_at.is_none()) {
        named.retain(|board| board.archived_at.is_none());
    }
    if named.len() > 1 {
        let choices = named.iter().map(Board::choice).collect();
        return Err(projects::Refusal::WhichBoard(choices).into());
    }
    named.pop().ok_or(Error::NotFound("board"))
}

/// Refuses an archived board, saying what has to be restored.
fn must_be_open(board: Board) -> Result<Board> {
    match board.archived_at {
        None => Ok(board),
        Some(_) if board.project.archived => {
            Err(projects::Refusal::Archived(board.project.slug).into())
        }
        Some(_) => Err(Refusal::BoardArchived.into()),
    }
}

/// `find`, for what an archived board does not take.
pub(super) fn find_open(
    connection: &Connection,
    projects: &Projects,
    project: Option<&ProjectRef>,
    reference: &str,
) -> Result<Board> {
    must_be_open(find(connection, projects, project, reference)?)
}

/// Finds a column by name on this board, or by id anywhere in the workspace.
pub(super) fn find_column(
    connection: &Connection,
    board_id: &str,
    reference: &str,
) -> Result<Column> {
    connection
        .query_row(
            &format!(
                "{COLUMN} WHERE col.id = ?2 OR (col.board_id = ?1 AND col.name = ?2)
                 ORDER BY col.id = ?2 DESC LIMIT 1"
            ),
            (board_id, reference),
            column_from_row,
        )
        .optional()?
        .ok_or(Error::NotFound("column"))
}

pub(super) fn column_by_id(connection: &Connection, id: &str) -> Result<Option<Column>> {
    Ok(connection
        .query_row(
            &format!("{COLUMN} WHERE col.id = ?1"),
            [id],
            column_from_row,
        )
        .optional()?)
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

/// Which boards to list.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Which {
    /// Those of this project, by id or slug.
    pub project: Option<String>,
    /// The archived ones instead.
    #[serde(default)]
    pub archived: bool,
}

impl From<bool> for Which {
    fn from(archived: bool) -> Self {
        Self {
            project: None,
            archived,
        }
    }
}

/// Oldest first, which is also the order that `cards::list` goes through them.
pub fn list(
    app: &App,
    actor: &Actor,
    slug: &str,
    which: impl Into<Which>,
    page: &PageRequest,
) -> Result<Page<Board>> {
    let which = which.into();
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let projects = Projects::of(connection, access)?;
        let project = projects.filter(which.project.as_deref())?;
        let rows = load(
            connection,
            &projects,
            if which.archived {
                concat!(board_archived_at!(), " IS NOT NULL")
            } else {
                OPEN
            },
            (project.as_deref(), None, page.after()?, page.fetch()),
        )?;
        Ok(Page::build(rows, page, |board| board.position))
    })
}

/// What the columns of the workspace are for, by their names, which is how events tell of them. One name that is of two
/// kinds, on two boards, tells nothing, and is not there.
pub fn kinds(app: &App, actor: &Actor, slug: &str) -> Result<HashMap<String, Kind>> {
    app.read(actor, slug, Role::Viewer, |connection, _| {
        let columns = query_all(
            connection,
            "SELECT name, min(kind) FROM board_columns
             GROUP BY name HAVING count(DISTINCT kind) = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(columns.into_iter().collect())
    })
}

/// One board, by id or name; None is the workspace's first.
pub fn get(app: &App, actor: &Actor, slug: &str, board: Option<&str>) -> Result<Board> {
    get_in(app, actor, slug, None, board)
}

/// `get`, of a project: a name may be of a board in each.
pub fn get_in(
    app: &App,
    actor: &Actor,
    slug: &str,
    project: Option<&str>,
    board: Option<&str>,
) -> Result<Board> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let projects = Projects::of(connection, access)?;
        let project = project.map(|project| projects.find(project)).transpose()?;
        match board {
            Some(board) => find(connection, &projects, project.as_ref(), board),
            None => {
                let project = project.as_ref().map(|project| project.id.as_str());
                first(connection, &projects, project)
            }
        }
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewBoard {
    pub name: String,
    /// By id or slug. The only project if None: with several, it has to be said.
    pub project: Option<String>,
}

impl From<&str> for NewBoard {
    fn from(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            project: None,
        }
    }
}

impl From<&String> for NewBoard {
    fn from(name: &String) -> Self {
        name.as_str().into()
    }
}

/// Creates a board with the three columns that a workspace's first one has, in its language.
pub fn create(app: &App, actor: &Actor, slug: &str, new: impl Into<NewBoard>) -> Result<Board> {
    let new = new.into();
    change_layout(app, actor, slug, |tx, access| {
        let name = check_text("name", &new.name, NAME_MAX)?;
        let projects = Projects::of(tx, access)?;
        let project = projects.for_new(new.project.as_deref())?;
        let id = add_board(
            tx,
            &project.id,
            &name,
            access.workspace.language,
            Timestamp::now(),
        )?;
        let mut payload = json!({ "name": name });
        if let Some(project) = project.told() {
            payload["project"] = project.into();
        }
        tx.record(access, board_event("created", &id, payload))?;
        find(tx, &projects, None, &id)
    })
}

fn board_event<'a>(verb: &'a str, id: &'a str, payload: Value) -> NewEvent<'a> {
    NewEvent {
        verb,
        subject_type: "board",
        subject_id: id,
        payload,
    }
}

/// After all others: a place is one board's alone in the workspace, since lists go on from it.
fn add_board(
    tx: &Connection,
    project: &str,
    name: &str,
    language: Language,
    now: Timestamp,
) -> Result<String> {
    let id = new_id();
    tx.execute(
        "INSERT INTO boards (id, project_id, name, position, created_at)
         SELECT ?1, ?2, ?3, coalesce(max(position), 0) + 1, ?4 FROM boards",
        (&id, project, name, now),
    )
    .map_err(|error| taken(error, Refusal::BoardNameTaken))?;
    add_columns(tx, &id, language, now)?;
    Ok(id)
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

/// What a new project starts with: a prefix for its cards, and one board.
pub(in crate::service) fn begin_project(
    tx: &Connection,
    project: &str,
    prefix: &str,
    language: Language,
    now: Timestamp,
) -> Result<()> {
    tx.execute(
        "INSERT INTO board_settings (project_id, card_prefix) VALUES (?1, ?2)",
        (project, prefix),
    )?;
    add_board(tx, project, defaults::board(language), language, now).map(drop)
}

/// Turns a UNIQUE violation into `refusal`; leaves other errors alone.
fn taken(error: rusqlite::Error, refusal: Refusal) -> Error {
    match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::ConstraintViolation) => refusal.into(),
        _ => error.into(),
    }
}

/// Refuses to take the last board from a project that is in use.
fn must_not_be_last(connection: &Connection, board: &Board) -> Result<()> {
    let sql = "SELECT EXISTS (SELECT 1 FROM boards
               WHERE project_id = ?1 AND id <> ?2 AND archived_at IS NULL)";
    let others: bool =
        connection.query_row(sql, (&board.project.id, &board.id), |row| row.get(0))?;
    match board.project.told() {
        _ if others => Ok(()),
        None => Err(Refusal::OnlyBoard.into()),
        Some(project) => Err(projects::Refusal::OnlyBoard(project.to_owned()).into()),
    }
}

/// Archives a board, or brings it back. It keeps its columns and cards, which can still be read,
/// commented on and moved to another board, but takes no new ones, and none of them is ready.
///
/// Refused while an agent holds one of its cards, and for the only board of its project. One whose project is
/// archived is brought back with it, and in no other way.
pub fn set_archived(
    app: &App,
    actor: &Actor,
    slug: &str,
    board: &str,
    archived: bool,
) -> Result<Board> {
    change_layout(app, actor, slug, |tx, access| {
        let projects = Projects::of(tx, access)?;
        let board = find(tx, &projects, None, board)?;
        if board.project.archived {
            return Err(projects::Refusal::Archived(board.project.slug).into());
        }
        if archived == board.archived_at.is_some() {
            return Ok(board);
        }
        let now = Timestamp::now();
        if archived {
            must_not_be_last(tx, &board)?;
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
        let verb = if archived { "archived" } else { "restored" };
        tx.record(
            access,
            board_event(verb, &board.id, json!({ "name": board.name })),
        )?;
        Ok(Board {
            archived_at,
            ..board
        })
    })
}

pub fn rename(app: &App, actor: &Actor, slug: &str, board: &str, name: &str) -> Result<Board> {
    change_layout(app, actor, slug, |tx, access| {
        let board = find_open(tx, &Projects::of(tx, access)?, None, board)?;
        let name = check_text("name", name, NAME_MAX)?;
        if name == board.name {
            return Ok(board);
        }
        tx.execute(
            "UPDATE boards SET name = ?1 WHERE id = ?2",
            (&name, &board.id),
        )
        .map_err(|error| taken(error, Refusal::BoardNameTaken))?;
        let payload = json!({ "from": board.name, "name": name });
        tx.record(access, board_event("renamed", &board.id, payload))?;
        Ok(Board { name, ..board })
    })
}

/// Moves a board to another project, with its columns and cards, whose keys stay, and whose claims go on. `name` is what
/// it is called there, if it cannot keep its own: every project starts with a board of the same name.
///
/// Refused for the only board of its project, as archiving it is, and out of an archived project, which brings its boards
/// back with it and not one by one. A board that was archived itself stays archived.
pub fn move_to(
    app: &App,
    actor: &Actor,
    slug: &str,
    board: &str,
    project: &str,
    name: Option<&str>,
) -> Result<Board> {
    change_layout(app, actor, slug, |tx, access| {
        let projects = Projects::of(tx, access)?;
        let board = find(tx, &projects, None, board)?;
        if board.project.archived {
            return Err(projects::Refusal::Archived(board.project.slug).into());
        }
        let to = projects.for_new(Some(project))?;
        let name = match name {
            Some(name) => check_text("name", name, NAME_MAX)?,
            None => board.name.clone(),
        };
        if to.id == board.project.id && name == board.name {
            return Ok(board);
        }
        if to.id == board.project.id {
            // It is `rename`, and refused as that is.
            if board.archived_at.is_some() {
                return Err(Refusal::BoardArchived.into());
            }
        } else if board.archived_at.is_none() {
            must_not_be_last(tx, &board)?;
        }
        tx.execute(
            "UPDATE boards SET project_id = ?1, name = ?2 WHERE id = ?3",
            (&to.id, &name, &board.id),
        )
        .map_err(|error| taken(error, Refusal::BoardNameTaken))?;
        if name != board.name {
            let payload = json!({ "from": board.name, "name": name });
            tx.record(access, board_event("renamed", &board.id, payload))?;
        }
        if to.id != board.project.id {
            let payload = json!({ "name": name, "from": board.project.name, "to": to.name });
            tx.record(access, board_event("moved", &board.id, payload))?;
        }
        find(tx, &projects, None, &board.id)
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
fn anchor(connection: &Connection, board: &Board, place: &Place) -> Result<Option<String>> {
    match place {
        Place::Top | Place::Bottom => Ok(None),
        Place::Before(other) | Place::After(other) => {
            Ok(Some(find_column(connection, &board.id, other)?.id))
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
        let board = find_open(tx, &Projects::of(tx, access)?, None, board)?;
        let place = new.place.unwrap_or(Place::Bottom);
        let anchor = anchor(tx, &board, &place)?;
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
        let board = find_open(tx, &Projects::of(tx, access)?, None, board)?;
        let mut column = column_of(tx, &board, column)?;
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
            let anchor = anchor(tx, &board, &place)?;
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
fn column_of(connection: &Connection, board: &Board, reference: &str) -> Result<Column> {
    let column = find_column(connection, &board.id, reference)?;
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
        let board = find_open(tx, &Projects::of(tx, access)?, None, board)?;
        let column = column_of(tx, &board, column)?;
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

pub const PREFIX_MAX: usize = 6;

pub(in crate::service) fn check_prefix(field: &'static str, prefix: &str) -> Result<String> {
    let prefix = prefix.trim().to_ascii_uppercase();
    let valid = prefix.starts_with(|c: char| c.is_ascii_uppercase())
        && prefix
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && prefix.len() <= PREFIX_MAX;
    if valid {
        return Ok(prefix);
    }
    Err(Error::invalid(
        field,
        "use 1 to 6 letters or digits, starting with a letter",
    ))
}

/// The prefix that new cards of a project get. The only one if None.
pub fn card_prefix_of(
    app: &App,
    actor: &Actor,
    slug: &str,
    project: Option<&str>,
) -> Result<String> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let projects = Projects::of(connection, access)?;
        let project = match project {
            Some(project) => projects.find(project)?,
            None => projects.for_new(None)?,
        };
        read_prefix(connection, &project)
    })
}

pub fn card_prefix(app: &App, actor: &Actor, slug: &str) -> Result<String> {
    card_prefix_of(app, actor, slug, None)
}

fn read_prefix(connection: &Connection, project: &ProjectRef) -> Result<String> {
    Ok(connection.query_row(
        "SELECT card_prefix FROM board_settings WHERE project_id = ?1",
        [&project.id],
        |row| row.get(0),
    )?)
}

/// Changes the prefix of the cards created from now on. Numbering goes on, and existing cards keep
/// their keys, since commits and messages refer to them.
pub fn set_card_prefix(app: &App, actor: &Actor, slug: &str, prefix: &str) -> Result<String> {
    set_card_prefix_of(app, actor, slug, None, prefix)
}

/// The same for one of several projects. One that another project has, or made cards with, is refused.
pub fn set_card_prefix_of(
    app: &App,
    actor: &Actor,
    slug: &str,
    project: Option<&str>,
    prefix: &str,
) -> Result<String> {
    app.write(actor, slug, Role::Admin, |tx, access| {
        let prefix = check_prefix("prefix", prefix)?;
        let project = Projects::of(tx, access)?.for_new(project)?;
        let from = read_prefix(tx, &project)?;
        if prefix != from {
            projects::take_prefix(tx, access, &project.id, &prefix)?;
            tx.execute(
                "UPDATE board_settings SET card_prefix = ?1 WHERE project_id = ?2",
                (&prefix, &project.id),
            )?;
            projects::leave_prefix(tx, access, &from)?;
            let mut payload = json!({ "from": from, "prefix": prefix });
            // The workspace's, as long as it has no other.
            let of = match project.told() {
                None => ("workspace", access.workspace_id()),
                Some(_) => {
                    payload["name"] = project.name.as_str().into();
                    ("project", project.id.as_str())
                }
            };
            tx.record(
                access,
                NewEvent {
                    verb: "card_prefix_changed",
                    subject_type: of.0,
                    subject_id: of.1,
                    payload,
                },
            )?;
        }
        Ok(prefix)
    })
}

#[cfg(test)]
mod tests {
    use super::COLUMN;
    use crate::service::plan;

    #[test]
    fn cards_are_counted_without_reading_them() {
        let plan = plan(&format!("{COLUMN} WHERE col.board_id = ?1"), ["b"]);
        assert!(plan.contains("c USING COVERING INDEX"), "{plan}");
    }
}
