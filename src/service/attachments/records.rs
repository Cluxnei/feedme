//! What the instance's admins are told of files, and what they do about them: how many were refused and why,
//! what the antivirus found, and removing a file from wherever it is. Never a file's name or its bytes.

use std::collections::{HashMap, HashSet};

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
use crate::service::upkeep;
use crate::service::{check_text, new_id, query_all};
use crate::time::Timestamp;
use crate::{App, Error, Result};

/// How long the counts and the finds are kept.
pub const KEPT_DAYS: i64 = 90;

pub(super) fn day(at: Timestamp) -> i64 {
    at.0.div_euclid(24 * 60 * 60 * 1000)
}

/// Counts a file that was refused.
pub(super) fn refused(tx: &Connection, refusal: &Refusal) -> Result<()> {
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

pub(super) fn found(tx: &Connection, find: &Find) -> Result<()> {
    let slug: String = tx.query_row(
        "SELECT slug FROM workspaces WHERE id = ?1",
        [find.workspace_id],
        |row| row.get(0),
    )?;
    // Found again, after a stop between telling here and in the workspace's file.
    let sql = "SELECT EXISTS (SELECT 1 FROM infected_files WHERE attachment_id = ?1)";
    if tx.query_row(sql, [find.attachment_id], |row| row.get(0))? {
        return Ok(());
    }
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
    app.platform_read(|connection| {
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
    let mut found = app.platform_read(|connection| {
        require_instance_admin(connection, actor)?;
        let rows = query_all(
            connection,
            "SELECT id, workspace_slug, attachment_id, author_kind, author_name, type, size, sha256, signature,
                    created_at, workspace_id
             FROM infected_files WHERE ?1 IS NULL OR id < ?1 ORDER BY id DESC LIMIT ?2",
            (page.after::<String>()?, page.fetch()),
            |row| {
                let found = Infected {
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
                };
                Ok((found, row.get::<_, String>(10)?))
            },
        )?;
        Ok(Page::build(rows, page, |(found, _)| found.id.clone()))
    })?;
    // Which are there still is for each workspace's file to say. If it cannot now, they are taken to be.
    let mut asked: HashMap<String, Vec<String>> = HashMap::new();
    for (one, workspace) in &found.items {
        let ids = asked.entry(workspace.clone()).or_default();
        ids.extend(one.attachment_id.clone());
    }
    let mut gone = HashSet::new();
    for (workspace, ids) in asked.iter().filter(|(_, ids)| !ids.is_empty()) {
        let missing = app.upkeep_read(workspace, |connection| {
            let sql =
                "SELECT value FROM json_each(?1) WHERE value NOT IN (SELECT id FROM attachments)";
            query_all(connection, sql, [json!(ids).to_string()], |row| {
                row.get::<_, String>(0)
            })
        });
        gone.extend(missing.unwrap_or_default());
    }
    for (one, _) in &mut found.items {
        one.attachment_id.take_if(|id| gone.contains(id));
    }
    Ok(Page {
        items: found.items.into_iter().map(|(one, _)| one).collect(),
        next_cursor: found.next_cursor,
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

/// Where a file is, and all of the same bytes: a workspace, and the ids there.
struct Copies {
    there: Vec<(String, Vec<String>)>,
    /// Of a workspace whose file could not be asked.
    unknown: Option<Error>,
}

/// Goes through the workspaces one after the other: nothing outside of them knows what is in each.
fn copies_of(app: &App, sha256: &str) -> Result<Copies> {
    let (mut there, mut unknown) = (Vec::new(), None);
    for workspace in upkeep::active(app)? {
        let ids = app.upkeep_read(&workspace, |connection| {
            let sql = "SELECT id FROM attachments WHERE sha256 = ?1 ORDER BY id";
            query_all(connection, sql, [sha256], |row| row.get::<_, String>(0))
        });
        match ids {
            Ok(ids) if ids.is_empty() => {}
            Ok(ids) => there.push((workspace, ids)),
            Err(error) => unknown = Some(error),
        }
    }
    Ok(Copies { there, unknown })
}

/// The file with this id, and the workspace that it is in.
fn find(app: &App, id: &str) -> Result<(Facts, Subject)> {
    let id = id.strip_prefix(super::SCHEME).unwrap_or(id).trim();
    let mut unknown = None;
    for workspace in upkeep::active(app)? {
        let found = app.upkeep_read(&workspace, |connection| {
            let sql = "SELECT type, size, sha256, created_at, author_kind, author_id FROM attachments WHERE id = ?1";
            let found = connection.query_row(sql, [id], |row| {
                let facts = Facts {
                    id: id.to_owned(),
                    workspace: String::new(),
                    author: String::new(),
                    kind: row.get(0)?,
                    size: row.get(1)?,
                    sha256: row.get(2)?,
                    created_at: row.get(3)?,
                    copies: 0,
                    workspaces: 0,
                };
                Ok((facts, row.get::<_, String>(4)?, row.get::<_, String>(5)?))
            });
            Ok(found.optional()?)
        });
        let (mut facts, author_kind, author_id) = match found {
            Ok(Some(found)) => found,
            Ok(None) => continue,
            Err(error) => {
                unknown = Some(error);
                continue;
            }
        };
        app.platform_read(|connection| {
            let sql = "SELECT slug FROM workspaces WHERE id = ?1";
            facts.workspace = connection.query_row(sql, [&workspace], |row| row.get(0))?;
            let author = name_of(connection, &author_kind, &author_id)?;
            facts.author = author.unwrap_or_else(|| "?".into());
            Ok(())
        })?;
        let subject = Subject {
            kind: Kind::Workspace,
            id: workspace,
            name: facts.workspace.clone(),
        };
        return Ok((facts, subject));
    }
    // It may be in the one that could not be asked.
    Err(unknown.unwrap_or(Error::NotFound("attachment")))
}

pub fn facts(app: &App, actor: &Actor, id: &str) -> Result<Facts> {
    app.platform_read(|connection| require_instance_admin(connection, actor))?;
    let (mut facts, _) = find(app, id)?;
    let copies = copies_of(app, &facts.sha256)?.there;
    facts.copies = copies.iter().map(|(_, ids)| ids.len() as i64).sum();
    facts.workspaces = copies.len() as i64;
    Ok(facts)
}

/// Removes one file, whichever workspace it is in. That workspace's people see that the instance's
/// administration did, and the reason is only for the audit log.
pub fn remove(app: &App, actor: &Actor, via: Via, id: &str, reason: &str) -> Result<Facts> {
    app.platform_read(|connection| require_instance_admin(connection, actor))?;
    let reason = check_text("reason", reason, REASON_MAX)?;
    let facts = facts(app, actor, id)?;
    let (_, workspace) = find(app, &facts.id)?;
    remove_from(app, actor, via, &facts, &workspace, &reason)?;
    Ok(facts)
}

/// The platform decides it and writes it in the audit log, and a task does it in the workspace.
fn remove_from(
    app: &App,
    actor: &Actor,
    via: Via,
    facts: &Facts,
    workspace: &Subject,
    reason: &str,
) -> Result<()> {
    app.platform_write(|tx| {
        require_instance_admin(tx, actor)?;
        // The admin has no place in the workspace: the operator, who is behind them, does it there.
        let access = Access::require(tx, &Actor::System, &workspace.name, Role::Admin)?;
        let keep_days = app.config().keep_removed_days;
        tx.remove_file(&access, &facts.id, keep_days);
        audit::append(
            tx,
            actor,
            via,
            NewEntry {
                action: "removed_file",
                subject: workspace,
                reason,
                details: json!({
                    "file": facts.id,
                    "type": facts.kind,
                    "size": facts.size,
                    "sha256": facts.sha256,
                }),
            },
        )
    })
}

/// Does it, in the workspace's own file. Nothing, if somebody was faster.
pub(in crate::service) fn remove_in(
    tx: &WriteTx,
    access: &Access,
    id: &str,
    keep_days: u32,
) -> Result<()> {
    let found = match super::find(tx, access, id) {
        Err(Error::NotFound(_)) => return Ok(()),
        found => found?,
    };
    let owner = match (&found.card, &found.page) {
        (Some(card), _) => Owner::Card(card.clone()),
        (None, page) => Owner::Page(page.clone().unwrap_or_default()),
    };
    let target = Target::find_any(tx, access, &owner)?;
    tx.execute("DELETE FROM attachments WHERE id = ?1", [id])?;
    cleaning::queue_for(tx, keep_days, access.workspace_id(), id, found.file.size)?;
    tx.unindex(access, "attachment", id)?;
    target.record(tx, access, "file_removed", &found.file)
}

/// Removes every file with the same bytes as this one, in all workspaces, this one last. Each by itself, so
/// that nobody waits for all of them: if it is cut short, asking again goes on. Returns how many it removed. If a
/// workspace could not be asked, it says so after the others are done.
pub fn remove_copies(app: &App, actor: &Actor, via: Via, id: &str, reason: &str) -> Result<usize> {
    app.platform_read(|connection| require_instance_admin(connection, actor))?;
    let reason = check_text("reason", reason, REASON_MAX)?;
    let (first, its) = find(app, id)?;
    let Copies { there, unknown } = copies_of(app, &first.sha256)?;
    let mut removed = 0;
    for (workspace, ids) in there {
        let sql = "SELECT slug FROM workspaces WHERE id = ?1";
        let slug =
            app.platform_read(|db| Ok(db.query_row(sql, [&workspace], |row| row.get(0))?))?;
        let subject = Subject {
            kind: Kind::Workspace,
            id: workspace,
            name: slug,
        };
        for id in ids.into_iter().filter(|id| *id != first.id) {
            let one = Facts {
                id,
                ..first.clone()
            };
            remove_from(app, actor, via, &one, &subject, &reason)?;
            removed += 1;
        }
    }
    if let Some(error) = unknown {
        // The one that was named stays, so that the same can be asked again.
        return Err(error);
    }
    remove_from(app, actor, via, &first, &its, &reason)?;
    Ok(removed + 1)
}
