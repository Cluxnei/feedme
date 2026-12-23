//! The log of what the instance's admins do about abuse: who, to whom, when and why. Append-only, and
//! apart from the events, which belong to the workspaces and are read there.

use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::Value;

use super::access::{Actor, require_instance_admin};
use super::query_all;
use super::suspensions::{Kind, Subject};
use crate::db::PlatformTx;
use crate::page::{Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Result};

/// Where an admin acted from. On the web they proved who they are; at the command line they said it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Cli,
    Web,
}

impl Via {
    fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Web => "web",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub id: i64,
    /// None for an operator who did not say which admin they are.
    pub actor_id: Option<String>,
    pub actor: String,
    pub via: String,
    /// Past tense: `suspended`, `banned`, `reinstated`.
    pub action: String,
    pub subject: Subject,
    pub reason: String,
    pub details: Value,
    pub created_at: Timestamp,
}

pub(super) struct NewEntry<'a> {
    pub action: &'a str,
    pub subject: &'a Subject,
    pub reason: &'a str,
    pub details: Value,
}

/// Call it in the transaction of what it tells of, which commits or rolls back with it.
pub(super) fn append(tx: &PlatformTx, actor: &Actor, via: Via, entry: NewEntry) -> Result<()> {
    let name: Option<String> = match actor.id() {
        None => None,
        Some(id) => tx
            .query_row("SELECT username FROM users WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?,
    };
    tx.execute(
        "INSERT INTO audit (actor_kind, actor_id, actor_name, via, action, subject_type, subject_id,
                            subject_name, reason, details, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        (
            actor.kind(),
            actor.id(),
            name.as_deref().unwrap_or("operator"),
            via.as_str(),
            entry.action,
            entry.subject.kind.as_str(),
            &entry.subject.id,
            &entry.subject.name,
            entry.reason,
            entry.details.to_string(),
            Timestamp::now(),
        ),
    )?;
    Ok(())
}

/// Newest first; of one subject, or of all.
pub fn list(
    app: &App,
    actor: &Actor,
    subject: Option<(Kind, &str)>,
    page: &PageRequest,
) -> Result<Page<Entry>> {
    app.platform_read(|connection| {
        require_instance_admin(connection, actor)?;
        let rows = query_all(
            connection,
            "SELECT id, actor_id, actor_name, via, action, subject_type, subject_id, subject_name,
                    reason, details, created_at
             FROM audit
             WHERE (?1 IS NULL OR id < ?1)
               AND (?2 IS NULL OR (subject_type = ?2 AND subject_id = ?3))
             ORDER BY id DESC LIMIT ?4",
            (
                page.after::<i64>()?,
                subject.map(|(kind, _)| kind.as_str()),
                subject.map(|(_, id)| id),
                page.fetch(),
            ),
            |row| {
                let details: String = row.get(9)?;
                Ok(Entry {
                    id: row.get(0)?,
                    actor_id: row.get(1)?,
                    actor: row.get(2)?,
                    via: row.get(3)?,
                    action: row.get(4)?,
                    subject: Subject {
                        kind: row.get(5)?,
                        id: row.get(6)?,
                        name: row.get(7)?,
                    },
                    reason: row.get(8)?,
                    details: serde_json::from_str(&details).unwrap_or_default(),
                    created_at: row.get(10)?,
                })
            },
        )?;
        Ok(Page::build(rows, page, |entry| entry.id))
    })
}
