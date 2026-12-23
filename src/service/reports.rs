//! Reports of abuse: anybody in a workspace, person or agent, tells the instance's admins about
//! something they can see there. Nobody in the workspace hears of it, its admins included.
//!
//! A report takes a copy of what it is about, and of nothing else, so an admin sees what was reported
//! without a way into the workspace, and also if it is changed afterwards. Reading one is recorded.

use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::access::{Access, Actor, Role, require_instance_admin};
use super::audit::{self, NewEntry, Via};
use super::suspensions::{Kind as SubjectKind, Subject};
use super::{check_text, new_id, query_all};
use crate::db::PlatformTx;
use crate::page::{Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Error, Result};

pub const REASON_MAX: usize = 1_000;
/// Of the copied text, in characters.
const COPY_MAX: usize = 20_000;
/// In a day, by one person or agent, and from one workspace.
const PER_REPORTER: i64 = 10;
const PER_WORKSPACE: i64 = 50;
/// How long the copy is kept once a report is dealt with, for an appeal.
pub const COPY_DAYS: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Card,
    Comment,
    Page,
    /// An attached file.
    File,
    Workspace,
}

impl What {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::Comment => "comment",
            Self::Page => "page",
            Self::File => "file",
            Self::Workspace => "workspace",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewReport {
    #[serde(rename = "type")]
    pub what: What,
    /// A card's key, a comment's or a file's id, or a page's slug. Nothing for the workspace.
    pub id: Option<String>,
    pub reason: String,
}

/// What whoever reports gets back: that it arrived, and how to refer to it.
#[derive(Debug, Clone, Serialize)]
pub struct Receipt {
    pub reference: String,
    pub created_at: Timestamp,
}

/// A report in the list: who and what kind, without the copy.
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub id: String,
    pub reference: String,
    pub workspace: String,
    /// `card`, `comment`, `page`, `file` or `workspace`.
    pub what: String,
    pub reporter: Subject,
    pub author: Option<Subject>,
    pub reason: String,
    pub created_at: Timestamp,
    pub closed_at: Option<Timestamp>,
    pub outcome: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    #[serde(flatten)]
    pub summary: Summary,
    /// What was reported, as it was then. For a comment, the title is its card's; for a file, its name.
    /// Both are empty once the copy was dropped.
    pub title: String,
    pub body: String,
    /// What a file was, in place of a body.
    pub file: Option<FileFacts>,
    /// Of what was reported, which may be gone.
    pub subject_id: String,
}

/// All that a report has of a file besides its name. Its bytes are never copied, and nothing here leads
/// to them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileFacts {
    /// Told from its bytes.
    #[serde(rename = "type")]
    pub kind: String,
    pub size: i64,
    /// Of the file as it was kept, which for a photo is without its metadata.
    pub sha256: String,
}

fn reference(id: &str) -> String {
    id.rsplit('-').next().unwrap_or(id).to_owned()
}

/// The copy that a report takes.
struct Copied {
    id: String,
    title: String,
    body: String,
    author: Option<(String, String)>,
}

/// Reports something of a workspace that the actor can see. Reporting it again while the first report
/// waits gives the same receipt.
pub fn create(app: &App, actor: &Actor, slug: &str, new: NewReport) -> Result<Receipt> {
    // The copy comes from the workspace's file and the report goes to the platform. If the server stops in between
    // there is no report, as whoever makes it sees.
    let (reporter, reason, copied) = app.read(actor, slug, Role::Viewer, |db, access| {
        let reporter = actor
            .id()
            .ok_or_else(|| Error::Forbidden("a report is made by a person or an agent".into()))?;
        let reason = check_text("reason", &new.reason, REASON_MAX)?;
        Ok((
            reporter,
            reason,
            copy(db, access, new.what, new.id.as_deref())?,
        ))
    })?;
    app.platform_write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Viewer)?;
        let waiting = tx
            .query_row(
                "SELECT id, created_at FROM reports
                 WHERE reporter_id = ?1 AND subject_type = ?2 AND subject_id = ?3 AND closed_at IS NULL",
                (reporter, new.what.as_str(), &copied.id),
                |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((id, created_at)) = waiting {
            return Ok(Receipt {
                reference: reference(&id),
                created_at,
            });
        }
        check_rate(tx, reporter, &access.workspace.id)?;
        let (id, now) = (new_id(), Timestamp::now());
        let author = match &copied.author {
            None => None,
            Some((kind, id)) => name_of(tx, kind, id)?.map(|name| (kind, id, name)),
        };
        tx.execute(
            "INSERT INTO reports
                 (id, workspace_id, workspace_slug, reporter_kind, reporter_id, reporter_name,
                  subject_type, subject_id, author_kind, author_id, author_name, title, body,
                  reason, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            (
                &id,
                &access.workspace.id,
                &access.workspace.slug,
                actor.kind(),
                reporter,
                name_of(tx, actor.kind(), reporter)?.unwrap_or_default(),
                new.what.as_str(),
                &copied.id,
                author.as_ref().map(|(kind, ..)| kind),
                author.as_ref().map(|(_, id, _)| id),
                author.as_ref().map(|(.., name)| name),
                &copied.title,
                copied.body.chars().take(COPY_MAX).collect::<String>(),
                reason,
                now,
            ),
        )?;
        Ok(Receipt {
            reference: reference(&id),
            created_at: now,
        })
    })
}

/// Every query is scoped by the workspace of `access`.
fn copy(connection: &Connection, access: &Access, what: What, id: Option<&str>) -> Result<Copied> {
    let workspace = &access.workspace;
    let id = id.map(str::trim).filter(|id| !id.is_empty());
    let (sql, missing) = match what {
        What::Workspace => {
            if id.is_some() {
                let message = "leave it out to report the workspace";
                return Err(Error::invalid("id", message));
            }
            return Ok(Copied {
                id: workspace.id.clone(),
                title: workspace.name.clone(),
                body: String::new(),
                author: None,
            });
        }
        What::Card => (
            "SELECT c.id, c.key || ' ' || c.title, c.description, e.actor_kind, e.actor_id
             FROM cards c
             LEFT JOIN events e ON e.project_id = c.project_id AND e.subject_type = 'card'
                 AND e.subject_id = c.id AND e.verb = 'created'
             WHERE c.project_id = ?1 AND (c.id = ?2 OR c.key = upper(?2))",
            "card",
        ),
        What::Comment => (
            "SELECT m.id, c.key || ' ' || c.title, m.body, m.author_kind, m.author_id
             FROM card_comments m JOIN cards c ON c.id = m.card_id
             WHERE c.project_id = ?1 AND m.id = ?2",
            "comment",
        ),
        What::Page => (
            "SELECT p.id, v.title, v.body, v.author_kind, v.author_id
             FROM page_names n JOIN pages p ON p.id = n.page_id
             JOIN page_versions v ON v.page_id = p.id AND v.number = p.version
             WHERE n.project_id = ?1 AND n.name = ?2",
            "page",
        ),
        // The columns of `FileFacts`, which `find` reads back.
        What::File => (
            "SELECT id, name, json_object('type', type, 'size', size, 'sha256', sha256),
                    author_kind, author_id
             FROM attachments WHERE project_id = ?1 AND id = ?2",
            "attachment",
        ),
    };
    let id = id.ok_or_else(|| {
        Error::invalid(
            "id",
            "say which: a card's key, a comment's or a file's id, or a page's slug",
        )
    })?;
    connection
        .query_row(sql, (&workspace.id, id), |row| {
            let author = row.get::<_, Option<String>>(3)?.zip(row.get(4)?);
            Ok(Copied {
                id: row.get(0)?,
                title: row.get(1)?,
                body: row.get(2)?,
                author,
            })
        })
        .optional()?
        .ok_or(Error::NotFound(missing))
}

/// How /admin and the audit log call a person or an agent.
pub(super) fn name_of(connection: &Connection, kind: &str, id: &str) -> Result<Option<String>> {
    let sql = match kind {
        "user" => "SELECT username FROM users WHERE id = ?1",
        "agent" => {
            "SELECT w.slug || '/' || a.name FROM agents a
             JOIN workspaces w ON w.id = a.workspace_id WHERE a.id = ?1"
        }
        _ => return Ok(None),
    };
    Ok(connection
        .query_row(sql, [id], |row| row.get(0))
        .optional()?)
}

/// Counted in the table itself, which a restart does not empty.
fn check_rate(connection: &Connection, reporter: &str, workspace_id: &str) -> Result<()> {
    let day = 24 * 60 * 60;
    let since = Timestamp::now().plus_seconds(-day);
    for (column, id, limit) in [
        ("reporter_id", reporter, PER_REPORTER),
        ("workspace_id", workspace_id, PER_WORKSPACE),
    ] {
        let sql = format!(
            "SELECT count(*), min(created_at) FROM reports WHERE {column} = ?1 AND created_at > ?2"
        );
        let (made, oldest): (i64, Option<Timestamp>) =
            connection.query_row(&sql, (id, since), |row| Ok((row.get(0)?, row.get(1)?)))?;
        if made >= limit {
            let left = oldest.map_or(day, |oldest| (oldest.0 - since.0) / 1000);
            return Err(Error::RateLimited {
                retry_after: left.max(0) as u64 + 1,
            });
        }
    }
    Ok(())
}

// ---- For the instance's admins ----

const COLUMNS: &str = "id, workspace_slug, subject_type, reporter_kind, reporter_id, reporter_name,
    author_kind, author_id, author_name, reason, created_at, closed_at, outcome";

fn from_row(row: &Row) -> rusqlite::Result<Summary> {
    let id: String = row.get(0)?;
    let author: Option<SubjectKind> = row.get(6)?;
    Ok(Summary {
        reference: reference(&id),
        id,
        workspace: row.get(1)?,
        what: row.get(2)?,
        reporter: Subject {
            kind: row.get(3)?,
            id: row.get(4)?,
            name: row.get(5)?,
        },
        author: match author {
            None => None,
            Some(kind) => Some(Subject {
                kind,
                id: row.get(7)?,
                name: row.get(8)?,
            }),
        },
        reason: row.get(9)?,
        created_at: row.get(10)?,
        closed_at: row.get(11)?,
        outcome: row.get(12)?,
    })
}

/// Those that wait, the oldest first; or those dealt with, the newest first.
pub fn list(app: &App, actor: &Actor, closed: bool, page: &PageRequest) -> Result<Page<Summary>> {
    app.platform_read(|connection| {
        require_instance_admin(connection, actor)?;
        let sql = if closed {
            format!(
                "SELECT {COLUMNS} FROM reports WHERE closed_at IS NOT NULL AND (?1 IS NULL OR id < ?1)
                 ORDER BY id DESC LIMIT ?2"
            )
        } else {
            format!(
                "SELECT {COLUMNS} FROM reports WHERE closed_at IS NULL AND (?1 IS NULL OR id > ?1)
                 ORDER BY id LIMIT ?2"
            )
        };
        let rows = query_all(
            connection,
            &sql,
            (page.after::<String>()?, page.fetch()),
            from_row,
        )?;
        Ok(Page::build(rows, page, |report| report.id.clone()))
    })
}

/// How many wait.
pub fn waiting(app: &App, actor: &Actor) -> Result<i64> {
    app.platform_read(|connection| {
        require_instance_admin(connection, actor)?;
        let sql = "SELECT count(*) FROM reports WHERE closed_at IS NULL";
        Ok(connection.query_row(sql, [], |row| row.get(0))?)
    })
}

/// Finds a report by its id or its reference.
fn find(connection: &Connection, id: &str) -> Result<(Report, Subject)> {
    connection
        .query_row(
            &format!(
                "SELECT {COLUMNS}, title, body, workspace_id, subject_id FROM reports
                 WHERE id = ?1 OR (length(?1) = 12 AND id LIKE '%-' || ?1)"
            ),
            [id],
            |row| {
                let summary = from_row(row)?;
                let workspace = Subject {
                    kind: SubjectKind::Workspace,
                    id: row.get(15)?,
                    name: summary.workspace.clone(),
                };
                let mut report = Report {
                    summary,
                    title: row.get(13)?,
                    body: row.get(14)?,
                    file: None,
                    subject_id: row.get(16)?,
                };
                if report.summary.what == What::File.as_str() {
                    report.file = serde_json::from_str(&std::mem::take(&mut report.body)).ok();
                }
                Ok((report, workspace))
            },
        )
        .optional()?
        .ok_or(Error::NotFound("report"))
}

/// Reads what was reported. That an admin did is recorded, with the workspace it is from.
pub fn read(app: &App, actor: &Actor, via: Via, id: &str) -> Result<Report> {
    app.platform_write(|tx| {
        require_instance_admin(tx, actor)?;
        let (report, workspace) = find(tx, id)?;
        record(
            tx,
            actor,
            via,
            "read_report",
            &report,
            &workspace,
            &report.summary.reason,
        )?;
        Ok(report)
    })
}

/// Marks a report as dealt with. `outcome` says what was done; whoever reported is not told.
pub fn close(app: &App, actor: &Actor, via: Via, id: &str, outcome: &str) -> Result<Summary> {
    app.platform_write(|tx| {
        require_instance_admin(tx, actor)?;
        let outcome = check_text("outcome", outcome, REASON_MAX)?;
        let (report, workspace) = find(tx, id)?;
        if report.summary.closed_at.is_some() {
            return Err(Error::Conflict("this report was already dealt with".into()));
        }
        let now = Timestamp::now();
        tx.execute(
            "UPDATE reports SET closed_at = ?1, outcome = ?2 WHERE id = ?3",
            (now, &outcome, &report.summary.id),
        )?;
        record(
            tx,
            actor,
            via,
            "closed_report",
            &report,
            &workspace,
            &outcome,
        )?;
        Ok(Summary {
            closed_at: Some(now),
            outcome: Some(outcome),
            ..report.summary
        })
    })
}

fn record(
    tx: &PlatformTx,
    actor: &Actor,
    via: Via,
    action: &str,
    report: &Report,
    workspace: &Subject,
    reason: &str,
) -> Result<()> {
    let entry = NewEntry {
        action,
        subject: workspace,
        reason,
        details: json!({ "report": report.summary.reference, "what": report.summary.what }),
    };
    audit::append(tx, actor, via, entry)
}

/// Drops the copies of what was dealt with long enough ago. The server calls it now and then. It acts
/// for nobody, which is why it takes no actor.
pub fn forget(app: &App) -> Result<()> {
    let before = Timestamp::now().plus_seconds(-COPY_DAYS * 24 * 60 * 60);
    const OLD: &str = "closed_at < ?1 AND (title <> '' OR body <> '')";
    let any: bool = app.platform_read(|connection| {
        let sql = format!("SELECT EXISTS (SELECT 1 FROM reports WHERE {OLD})");
        Ok(connection.query_row(&sql, [before], |row| row.get(0))?)
    })?;
    if any {
        app.platform_write(|tx| {
            let sql = format!("UPDATE reports SET title = '', body = '' WHERE {OLD}");
            tx.execute(&sql, [before])?;
            Ok(())
        })?;
    }
    Ok(())
}
