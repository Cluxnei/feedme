//! What the instance's admins are told of files, and what they do about them: how many were refused and why,
//! what the antivirus found, and removing a file from wherever it is. Never a file's name or its bytes.

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::json;

use super::{Owner, Refusal, Target, cleaning};
use crate::db::WriteTx;
use crate::page::{Page, PageRequest};
use crate::service::access::{Access, Actor, Role, require_instance_admin};
use crate::service::audit::{self, NewEntry, Via};
use crate::service::reports::name_of;
use crate::service::suspensions::{Kind, REASON_MAX, Subject};
use crate::service::{check_text, new_id, query_all};
use crate::time::Timestamp;
use crate::{App, Error, Result};

/// How long the counts and the finds are kept.
pub const KEPT_DAYS: i64 = 90;

pub(super) fn day(at: Timestamp) -> i64 {
    at.0.div_euclid(24 * 60 * 60 * 1000)
}

/// Counts a file that was refused.
pub(super) fn refused(tx: &WriteTx, refusal: &Refusal) -> Result<()> {
    tx.execute(
        "INSERT INTO file_refusals (day, reason, count) VALUES (?1, ?2, 1)
         ON CONFLICT DO UPDATE SET count = count + 1",
        (day(Timestamp::now()), refusal.code()),
    )?;
    Ok(())
}

/// Something that the antivirus found.
pub(super) struct Find<'a> {
    pub workspace_id: &'a str,
    /// None if it was refused as it came.
    pub attachment_id: Option<&'a str>,
    pub author_kind: &'a str,
    pub author_id: &'a str,
    pub kind: &'a str,
    pub size: i64,
    pub sha256: &'a str,
    pub signature: &'a str,
}

pub(super) fn found(tx: &WriteTx, find: &Find) -> Result<()> {
    let slug: String = tx.query_row(
        "SELECT slug FROM workspaces WHERE id = ?1",
        [find.workspace_id],
        |row| row.get(0),
    )?;
    let author = name_of(tx, find.author_kind, find.author_id)?;
    tx.execute(
        "INSERT INTO infected_files (id, workspace_id, workspace_slug, attachment_id, author_kind, author_id,
                                     author_name, type, size, sha256, signature, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        (
            new_id(),
            find.workspace_id,
            slug,
            find.attachment_id,
            find.author_kind,
            find.author_id,
            author.as_deref().unwrap_or("?"),
            find.kind,
            find.size,
            find.sha256,
            find.signature,
            Timestamp::now(),
        ),
    )?;
    Ok(())
}

/// How many files were refused for one reason, in the last day, week and `KEPT_DAYS`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refused {
    pub reason: String,
    pub day: i64,
    pub week: i64,
    pub all: i64,
}

/// The most frequent first.
pub fn refusals(app: &App, actor: &Actor) -> Result<Vec<Refused>> {
    app.read(|connection| {
        require_instance_admin(connection, actor)?;
        let today = day(Timestamp::now());
        query_all(
            connection,
            "SELECT reason, coalesce(sum(count) FILTER (WHERE day = ?1), 0),
                    coalesce(sum(count) FILTER (WHERE day > ?1 - 7), 0), sum(count)
             FROM file_refusals WHERE day > ?1 - ?2 GROUP BY reason ORDER BY 4 DESC, reason",
            (today, KEPT_DAYS),
            |row| {
                Ok(Refused {
                    reason: row.get(0)?,
                    day: row.get(1)?,
                    week: row.get(2)?,
                    all: row.get(3)?,
                })
            },
        )
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Infected {
    pub id: String,
    pub workspace: String,
    /// Of a file that was attached before it was found, and is there still.
    pub attachment_id: Option<String>,
    /// `user` or `agent`, and a username or `workspace/agent`.
    pub author_kind: String,
    pub author: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub size: i64,
    pub sha256: String,
    pub signature: String,
    pub created_at: Timestamp,
}

/// What the antivirus found, newest first.
pub fn infected(app: &App, actor: &Actor, page: &PageRequest) -> Result<Page<Infected>> {
    app.read(|connection| {
        require_instance_admin(connection, actor)?;
        let rows = query_all(
            connection,
            "SELECT i.id, i.workspace_slug, f.id, i.author_kind, i.author_name, i.type, i.size, i.sha256,
                    i.signature, i.created_at
             FROM infected_files i LEFT JOIN attachments f ON f.id = i.attachment_id
             WHERE ?1 IS NULL OR i.id < ?1 ORDER BY i.id DESC LIMIT ?2",
            (page.after::<String>()?, page.fetch()),
            |row| {
                Ok(Infected {
                    id: row.get(0)?,
                    workspace: row.get(1)?,
                    attachment_id: row.get(2)?,
                    author_kind: row.get(3)?,
                    author: row.get(4)?,
                    kind: row.get(5)?,
                    size: row.get(6)?,
                    sha256: row.get(7)?,
                    signature: row.get(8)?,
                    created_at: row.get(9)?,
                })
            },
        )?;
        Ok(Page::build(rows, page, |found| found.id.clone()))
    })
}

/// What an instance's admin sees of a file, to be sure that it is the one.
#[derive(Debug, Clone, Serialize)]
pub struct Facts {
    pub id: String,
    pub workspace: String,
    pub author: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub size: i64,
    pub sha256: String,
    pub created_at: Timestamp,
    /// The files with the same bytes on the instance, this one included, and in how many workspaces.
    pub copies: i64,
    pub workspaces: i64,
}

fn facts_in(connection: &Connection, id: &str) -> Result<(Facts, Subject)> {
    let id = id.strip_prefix(super::SCHEME).unwrap_or(id).trim();
    let (mut facts, workspace_id, author_kind, author_id) = connection
        .query_row(
            "SELECT f.id, w.slug, f.type, f.size, f.sha256, f.created_at, w.id, f.author_kind, f.author_id
             FROM attachments f JOIN workspaces w ON w.id = f.workspace_id WHERE f.id = ?1",
            [id],
            |row| {
                let facts = Facts {
                    id: row.get(0)?,
                    workspace: row.get(1)?,
                    author: String::new(),
                    kind: row.get(2)?,
                    size: row.get(3)?,
                    sha256: row.get(4)?,
                    created_at: row.get(5)?,
                    copies: 0,
                    workspaces: 0,
                };
                let author: (String, String) = (row.get(7)?, row.get(8)?);
                Ok((facts, row.get::<_, String>(6)?, author.0, author.1))
            },
        )
        .optional()?
        .ok_or(Error::NotFound("attachment"))?;
    facts.author = name_of(connection, &author_kind, &author_id)?.unwrap_or_else(|| "?".into());
    (facts.copies, facts.workspaces) = connection.query_row(
        "SELECT count(*), count(DISTINCT workspace_id) FROM attachments WHERE sha256 = ?1",
        [&facts.sha256],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let workspace = Subject {
        kind: Kind::Workspace,
        id: workspace_id,
        name: facts.workspace.clone(),
    };
    Ok((facts, workspace))
}

pub fn facts(app: &App, actor: &Actor, id: &str) -> Result<Facts> {
    app.read(|connection| {
        require_instance_admin(connection, actor)?;
        facts_in(connection, id).map(|(facts, _)| facts)
    })
}

/// Removes one file, whichever workspace it is in. That workspace's people see that the instance's
/// administration did, and the reason is only for the audit log.
pub fn remove(app: &App, actor: &Actor, via: Via, id: &str, reason: &str) -> Result<Facts> {
    app.write(|tx| {
        require_instance_admin(tx, actor)?;
        let reason = check_text("reason", reason, REASON_MAX)?;
        let (facts, workspace) = facts_in(tx, id)?;
        // The admin has no place in the workspace: the operator, who is behind them, does it there.
        let access = Access::require(tx, &Actor::System, &facts.workspace, Role::Admin)?;
        let found = super::find(tx, &access, &facts.id)?;
        let owner = match (&found.card, &found.page) {
            (Some(card), _) => Owner::Card(card.clone()),
            (None, page) => Owner::Page(page.clone().unwrap_or_default()),
        };
        let target = Target::find_any(tx, &access, &owner)?;
        tx.execute("DELETE FROM attachments WHERE id = ?1", [&facts.id])?;
        cleaning::queue(tx, app, &access.workspace.id, &facts.id, facts.size)?;
        tx.unindex(&access, "attachment", &facts.id)?;
        target.record(tx, &access, "file_removed", &found.file)?;
        audit::append(
            tx,
            actor,
            via,
            NewEntry {
                action: "removed_file",
                subject: &workspace,
                reason: &reason,
                details: json!({
                    "file": facts.id,
                    "type": facts.kind,
                    "size": facts.size,
                    "sha256": facts.sha256,
                }),
            },
        )?;
        Ok(facts)
    })
}

/// Removes every file with the same bytes as this one, in all workspaces, this one last. Each by itself, so
/// that nobody waits for all of them: if it is cut short, asking again goes on. Returns how many it removed.
pub fn remove_copies(app: &App, actor: &Actor, via: Via, id: &str, reason: &str) -> Result<usize> {
    let facts = facts(app, actor, id)?;
    let mut removed = 0;
    loop {
        let next: Option<String> = app.read(|connection| {
            Ok(connection
                .query_row(
                    "SELECT id FROM attachments WHERE sha256 = ?1 ORDER BY id = ?2, id LIMIT 1",
                    (&facts.sha256, &facts.id),
                    |row| row.get(0),
                )
                .optional()?)
        })?;
        let Some(next) = next else {
            return Ok(removed);
        };
        match remove(app, actor, via, &next, reason) {
            Ok(_) => removed += 1,
            // Somebody was faster.
            Err(Error::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
    }
}
