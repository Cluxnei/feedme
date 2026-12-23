//! The board: boards, columns, cards, claims and comments.
//!
//! - Viewers read; members change everything here, comments included. A viewer does not comment,
//!   because agents act on what they read on a card: a comment is a way to change things.
//! - Boards and columns themselves are changed by members that are agents, and by people who are
//!   admins: see `boards`.
//! - A claim says which agent is working on a card. It is active until its lease runs out, by the
//!   clock and nothing else, so an expiry needs no job to take effect. The event that tells of it is
//!   written by the next change to the workspace's boards, or by `claims::log_expired`.
//! - While a claim is active, only its holder changes what the work is (`cards::update` has the
//!   list). Anyone may still comment, link pages, attach files, label, prioritize and reorder; an admin may
//!   release it.

pub mod boards;
pub mod cards;
pub mod claims;
pub mod comments;
pub mod mentions;
pub mod pages;

use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::access::{Access, Actor, Role};
use crate::db::WriteTx;
use crate::{Error, Result};

/// What a column means, whatever it is called.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Todo,
    Doing,
    Done,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Doing => "doing",
            Self::Done => "done",
        }
    }
}

impl ToSql for Kind {
    fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
        self.as_str().to_sql(a)
    }
}

impl FromSql for Kind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "todo" => Ok(Self::Todo),
            "doing" => Ok(Self::Doing),
            "done" => Ok(Self::Done),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    #[default]
    None,
    Low,
    Medium,
    High,
    Urgent,
}

impl ToSql for Priority {
    fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
        (*self as i64).to_sql(a)
    }
}

impl FromSql for Priority {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_i64()? {
            0 => Ok(Self::None),
            1 => Ok(Self::Low),
            2 => Ok(Self::Medium),
            3 => Ok(Self::High),
            4 => Ok(Self::Urgent),
            other => Err(FromSqlError::OutOfRange(other)),
        }
    }
}

/// Where to put a card in its column, or a column on its board. In JSON: `"top"`, `"bottom"`,
/// `{"before": "FM-3"}`, `{"after": "FM-3"}`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Top,
    Bottom,
    Before(String),
    After(String),
}

/// A user or an agent, as an assignee or an author.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Person {
    pub kind: String,
    pub id: String,
    pub name: String,
}

/// Starts every change to the board: checks access, then logs the claims that ran out, so that the
/// log tells of an expiry before it tells of what came after.
pub(in crate::service) fn open(tx: &WriteTx, actor: &Actor, slug: &str) -> Result<Access> {
    let access = Access::require(tx, actor, slug, Role::Member)?;
    claims::log_expired_in(tx, Some(&access.workspace.id))?;
    Ok(access)
}

/// Finds a current member or active agent of the workspace, by id or name: an agent's, or a
/// user's username or display name, which is the one that answers show.
fn find_person(
    connection: &Connection,
    access: &Access,
    field: &'static str,
    reference: &str,
) -> Result<Person> {
    let mut found = super::query_all(
        connection,
        "SELECT 'user', u.id, u.display_name FROM users u
         JOIN memberships m ON m.user_id = u.id AND m.workspace_id = ?1
         WHERE u.id = ?2 OR u.username = ?2 OR u.display_name = ?2
         UNION ALL
         SELECT 'agent', id, name FROM agents
         WHERE workspace_id = ?1 AND deactivated_at IS NULL AND (id = ?2 OR name = ?2)",
        (&access.workspace.id, reference),
        |row| {
            Ok(Person {
                kind: row.get(0)?,
                id: row.get(1)?,
                name: row.get(2)?,
            })
        },
    )?;
    if found.len() > 1 {
        return Err(Error::invalid(
            field,
            "more than one have this name: use the id",
        ));
    }
    found.pop().ok_or_else(|| {
        Error::invalid(
            field,
            "no member or active agent of the workspace has this name or id",
        )
    })
}

/// Rows ordered by `position` under one parent.
#[derive(Clone, Copy)]
enum Siblings<'a> {
    /// The columns of this board.
    Columns(&'a str),
    /// The cards of this column.
    Cards(&'a str),
}

impl Siblings<'_> {
    /// Makes room at the place and returns its position, for `moving` to be put there. `moving` is
    /// the position that the row has among these siblings already, if it is one of them: None comes
    /// back when it would not move. `anchor` is the id of the sibling `Before` and `After` name.
    fn make_room(
        self,
        tx: &WriteTx,
        place: &Place,
        anchor: Option<&str>,
        moving: Option<i64>,
    ) -> Result<Option<i64>> {
        let (table, parent, id) = match self {
            Self::Columns(id) => ("board_columns", "board_id", id),
            Self::Cards(id) => ("cards", "column_id", id),
        };
        let edge = |sql: &str| -> Result<Option<i64>> {
            let sql = format!("SELECT {sql}(position) FROM {table} WHERE {parent} = ?1");
            Ok(tx.query_row(&sql, [id], |row| row.get(0))?)
        };
        let target = match place {
            Place::Top => {
                let first = edge("min")?;
                if moving.is_some() && moving == first {
                    return Ok(None);
                }
                return Ok(Some(first.unwrap_or(1) - 1));
            }
            Place::Bottom => {
                let last = edge("max")?;
                if moving.is_some() && moving == last {
                    return Ok(None);
                }
                return Ok(Some(last.unwrap_or(0) + 1));
            }
            Place::Before(_) | Place::After(_) => {
                let sql = format!("SELECT position FROM {table} WHERE {parent} = ?1 AND id = ?2");
                tx.query_row(&sql, (id, anchor), |row| row.get::<_, i64>(0))
                    .optional()?
                    .ok_or_else(|| Error::invalid("place", "that one is not in the same column"))?
            }
        };
        let before = matches!(place, Place::Before(_));
        if let Some(moving) = moving {
            let (low, high) = if before {
                (moving, target)
            } else {
                (target, moving)
            };
            let sql = format!(
                "SELECT EXISTS (SELECT 1 FROM {table}
                 WHERE {parent} = ?1 AND position > ?2 AND position < ?3)"
            );
            let between: bool = tx.query_row(&sql, (id, low, high), |row| row.get(0))?;
            // Beside it already, or it is the anchor itself.
            if moving == target || (low < high && !between) {
                return Ok(None);
            }
        }
        let position = if before { target } else { target + 1 };
        tx.execute(
            &format!(
                "UPDATE {table} SET position = position + 1 WHERE {parent} = ?1 AND position >= ?2"
            ),
            (id, position),
        )?;
        Ok(Some(position))
    }
}
