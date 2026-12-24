//! Stopping abuse: suspending a person, an agent or a workspace, and banning a person. Only for the
//! instance's admins and the operator; never for an agent, whatever its role.
//!
//! Nothing is deleted, and nothing is copied to what a suspension reaches: `refuse_actor` and
//! `refuse_workspace` are asked at each request, by `auth::authenticate` and by `Access::require`, so
//! one holds from the next request on, ends by the clock, and leaves no trace when it is lifted. A
//! person's suspension stops the agents they answer for too, wherever those are.

use std::fmt;

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::access::{Access, Actor, Role, require_instance_admin, role_of_user};
use super::agents::Agent;
use super::audit::{self, NewEntry, Via};
use super::codes;
use super::{check_text, new_id, query_all};
use crate::db::PlatformTx;
use crate::page::{Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Error, Result};

pub const REASON_MAX: usize = 500;

/// What can be suspended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    User,
    Agent,
    Workspace,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
            Self::Workspace => "workspace",
        }
    }
}

impl FromSql for Kind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "user" => Ok(Self::User),
            "agent" => Ok(Self::Agent),
            "workspace" => Ok(Self::Workspace),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Subject {
    #[serde(rename = "type")]
    pub kind: Kind,
    pub id: String,
    /// A username, `workspace/agent`, or a slug.
    pub name: String,
}

/// A suspension, as the instance's admins see it.
#[derive(Debug, Clone, Serialize)]
pub struct Suspension {
    pub id: String,
    pub subject: Subject,
    pub ban: bool,
    pub reason: String,
    pub note: Option<String>,
    pub created_at: Timestamp,
    pub until: Option<Timestamp>,
}

impl Suspension {
    pub fn reference(&self) -> &str {
        reference(&self.id)
    }
}

/// What who is suspended gives when they appeal: the random end of the id.
fn reference(id: &str) -> &str {
    id.rsplit('-').next().unwrap_or(id)
}

const COLUMNS: &str =
    "id, subject_type, subject_id, subject_name, ban, reason, note, created_at, until";

/// Holds at `?1`.
const STANDING: &str = "lifted_at IS NULL AND (until IS NULL OR until > ?1)";

fn from_row(row: &Row) -> rusqlite::Result<Suspension> {
    Ok(Suspension {
        id: row.get(0)?,
        subject: Subject {
            kind: row.get(1)?,
            id: row.get(2)?,
            name: row.get(3)?,
        },
        ban: row.get(4)?,
        reason: row.get(5)?,
        note: row.get(6)?,
        created_at: row.get(7)?,
        until: row.get(8)?,
    })
}

/// SQL that is true if the user whose id is in `column` is not suspended at `?1`.
fn active_user(column: &str) -> String {
    not_suspended(Kind::User, column, "?1")
}

/// SQL that is true if what has its id in `column` is not suspended itself, at the parameter `now`.
pub(super) fn not_suspended(kind: Kind, column: &str, now: &str) -> String {
    let (kind, standing) = (kind.as_str(), STANDING.replace("?1", now));
    format!(
        "NOT EXISTS (SELECT 1 FROM suspensions
             WHERE subject_type = '{kind}' AND subject_id = {column} AND {standing})"
    )
}

// ---- What a request meets ----

/// What is told to who is stopped. An agent reads it as text (`Display`); a person gets a page, in
/// their language.
#[derive(Debug, Clone, Serialize)]
pub struct Notice {
    pub subject: Kind,
    pub ban: bool,
    /// None where whoever reads it may be somebody else than who it was written for.
    pub reason: Option<String>,
    pub until: Option<Timestamp>,
    /// To be given when appealing.
    pub reference: String,
    /// Where to appeal, if the instance says so. `App` fills it in.
    pub contact: Option<String>,
}

impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self.subject {
            Kind::User => "the person this agent answers to is suspended",
            Kind::Agent => "this agent is suspended",
            Kind::Workspace => "this workspace is suspended",
        })?;
        if let Some(until) = self.until {
            write!(f, " until {}", until.rfc3339())?;
        }
        f.write_str(" by the administrators of this server. ")?;
        if let Some(reason) = &self.reason {
            write!(f, "The reason: {}. ", reason.trim_end_matches('.'))?;
        }
        f.write_str(
            "Stop here and tell your user. Do not retry, and do not look for another way in: every \
             call gets this answer. ",
        )?;
        match &self.contact {
            Some(contact) => write!(f, "Your user can appeal: {contact}, ")?,
            None => f.write_str("Your user can appeal to whoever runs this server, ")?,
        }
        write!(f, "with the reference {}", self.reference)
    }
}

/// The suspension that holds now, by the unique index.
fn standing(connection: &Connection, kind: Kind, id: &str) -> Result<Option<Suspension>> {
    let sql = format!(
        "SELECT {COLUMNS} FROM suspensions
         WHERE subject_type = ?2 AND subject_id = ?3 AND {STANDING}"
    );
    Ok(connection
        .prepare_cached(&sql)?
        .query_row((Timestamp::now(), kind.as_str(), id), from_row)
        .optional()?)
}

fn refuse(connection: &Connection, kind: Kind, id: &str, tell_why: bool) -> Result<()> {
    match standing(connection, kind, id)? {
        None => Ok(()),
        Some(suspension) => Err(Error::Suspended(Box::new(Notice {
            subject: kind,
            ban: suspension.ban,
            reference: suspension.reference().to_owned(),
            reason: tell_why.then_some(suspension.reason),
            until: suspension.until,
            contact: None,
        }))),
    }
}

/// Refuses a suspended person; and an agent if it, who answers for it, or its workspace is.
pub(super) fn refuse_actor(connection: &Connection, actor: &Actor) -> Result<()> {
    match actor {
        Actor::System => Ok(()),
        Actor::User { id } => refuse(connection, Kind::User, id, true),
        Actor::Agent { id } => {
            let (person, workspace): (String, String) = connection
                .prepare_cached("SELECT created_by, workspace_id FROM agents WHERE id = ?1")?
                .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
            refuse(connection, Kind::Agent, id, true)?;
            // Others may be reading over the agent's shoulder: the reason is that person's.
            refuse(connection, Kind::User, &person, false)?;
            refuse_workspace(connection, &workspace)
        }
    }
}

/// Refuses to connect an agent that is suspended, by itself or with its person: whatever it is given does
/// not work. One whose person left is judged alone, since whoever connects it answers for it from then on.
pub(super) fn refuse_connecting(
    connection: &Connection,
    access: &Access,
    agent: &Agent,
) -> Result<()> {
    let person = &agent.created_by;
    let stopped = standing(connection, Kind::Agent, &agent.id)?.is_some()
        || (role_of_user(connection, person, &access.workspace.id)?.is_some()
            && standing(connection, Kind::User, person)?.is_some());
    if stopped {
        Err(Refusal::AgentSuspended.into())
    } else {
        Ok(())
    }
}

/// Only for who is known to be in the workspace: to others it does not exist.
pub(super) fn refuse_workspace(connection: &Connection, id: &str) -> Result<()> {
    refuse(connection, Kind::Workspace, id, true)
}

/// A suspension ends the sessions that were open when it began, for good: who comes back logs in
/// again. While it holds they are what tells the person about it.
pub(super) fn check_session(
    connection: &Connection,
    user_id: &str,
    opened_at: Timestamp,
) -> Result<()> {
    refuse(connection, Kind::User, user_id, true)?;
    let ended: bool = connection
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM suspensions
                 WHERE subject_type = 'user' AND subject_id = ?1 AND created_at >= ?2)",
        )?
        .query_row((user_id, opened_at), |row| row.get(0))?;
    if ended {
        Err(Error::Unauthenticated)
    } else {
        Ok(())
    }
}

/// Whether a ban keeps this username. Every way of creating or renaming an account has to ask, through
/// `users::check_username`, also once the banned account itself is gone.
pub(super) fn is_banned_username(connection: &Connection, username: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM suspensions
             WHERE subject_name = ?1 AND ban AND lifted_at IS NULL)",
        [username],
        |row| row.get(0),
    )?)
}

/// Whether the workspace has a human admin who is not suspended, besides `except`.
pub(super) fn has_active_admin(
    connection: &Connection,
    workspace_id: &str,
    except: &str,
) -> Result<bool> {
    let sql = format!(
        "SELECT EXISTS (SELECT 1 FROM memberships m
             WHERE m.workspace_id = ?2 AND m.role = 'admin' AND m.user_id <> ?3 AND {})",
        active_user("m.user_id")
    );
    Ok(
        connection.query_row(&sql, (Timestamp::now(), workspace_id, except), |row| {
            row.get(0)
        })?,
    )
}

// ---- What an admin does ----

/// Why an admin cannot do it. Typed, so that the web UI says it in the reader's language.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("you cannot suspend yourself")]
    Yourself,
    #[error("this is the only instance admin who is not suspended")]
    LastAdmin,
    #[error("only a person can be banned: suspend it without an end instead")]
    OnlyPeopleAreBanned,
    #[error("it is not suspended")]
    NotSuspended,
    /// To whoever did not say that they saw the ban: a suspension may end by itself, and a ban does not.
    #[error(
        "it is banned, since {} by {by}, and a suspension would take the place of the ban. Nothing was \
         changed: reinstate first, then suspend", since.rfc3339()
    )]
    Banned { since: Timestamp, by: String },
    /// Somebody else was faster than who had the page open.
    #[error("what holds now is not what you were shown, and nothing was changed: look again")]
    Changed,
    #[error("this agent was deactivated, and can never act again")]
    Deactivated,
    /// Said to a workspace's admin, who learns that it is and no more: not why, until when, or whether it
    /// is the agent or the person who answers for it.
    #[error(
        "this agent is suspended by whoever runs this server: until that ends, no token or code \
         works for it"
    )]
    AgentSuspended,
}

#[derive(Debug, Clone, Default)]
pub struct NewSuspension {
    pub reason: String,
    pub note: Option<String>,
    pub until: Option<Timestamp>,
    pub ban: bool,
    /// The reference of what held when whoever does this looked, empty if nothing did: it changes nothing if
    /// something else holds by now. Without it, a ban stays, unless this is one too.
    pub shown: Option<String>,
}

/// What a suspension did besides.
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub suspension: Suspension,
    /// Without those in a workspace whose file could not be written to: they are released once it can.
    pub claims_released: usize,
    /// The workspaces that it left without an active human admin. They go on for their members, with
    /// nobody to manage them until the operator names another (`feedme admin set-member`).
    pub without_admin: Vec<String>,
}

/// The day a suspension ends, `2026-12-30`: it is over as that day begins, in UTC.
pub fn parse_end(day: &str) -> Result<Timestamp> {
    day.trim()
        .parse::<jiff::civil::Date>()
        .ok()
        .and_then(|day| day.to_zoned(jiff::tz::TimeZone::UTC).ok())
        .map(|start| Timestamp(start.timestamp().as_millisecond()))
        .ok_or_else(|| Error::invalid("until", "write a day as in 2026-12-30"))
}

fn find(connection: &Connection, kind: Kind, name: &str) -> Result<Subject> {
    let (sql, first, second, missing) = match kind {
        Kind::User => (
            "SELECT id, username FROM users WHERE username = ?1 AND ?2 = ''",
            name,
            "",
            "user",
        ),
        Kind::Workspace => (
            "SELECT id, slug FROM workspaces WHERE slug = ?1 AND ?2 = ''",
            name,
            "",
            "workspace",
        ),
        Kind::Agent => {
            let (workspace, agent) = name.split_once('/').ok_or_else(|| {
                Error::invalid(
                    "name",
                    "write an agent as workspace/agent, as in casa/codex",
                )
            })?;
            (
                "SELECT a.id, w.slug || '/' || a.name FROM agents a
                 JOIN workspaces w ON w.id = a.workspace_id WHERE w.slug = ?1 AND a.name = ?2",
                workspace,
                agent,
                "agent",
            )
        }
    };
    connection
        .query_row(sql, (first, second), |row| {
            Ok(Subject {
                kind,
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })
        .optional()?
        .ok_or(Error::NotFound(missing))
}

/// Refuses if what holds is not what whoever decides was shown (see `NewSuspension::shown`).
fn check_shown(standing: Option<&Suspension>, shown: &str) -> Result<()> {
    if standing.map_or("", Suspension::reference) == shown {
        Ok(())
    } else {
        Err(Refusal::Changed.into())
    }
}

/// Refuses to put a suspension in the place of a ban that nobody said they had seen.
fn refuse_over_ban(connection: &Connection, standing: &Suspension) -> Result<()> {
    let by = connection
        .query_row(
            "SELECT actor_name FROM audit
             WHERE subject_type = ?1 AND subject_id = ?2 AND action = 'banned' ORDER BY id DESC LIMIT 1",
            (standing.subject.kind.as_str(), &standing.subject.id),
            |row| row.get(0),
        )
        .optional()?;
    Err(Refusal::Banned {
        since: standing.created_at,
        by: by.unwrap_or_else(|| "nobody known".into()),
    }
    .into())
}

/// Stops a person, an agent or a workspace from now on. Doing it to who is suspended already changes
/// the reason and the end, or turns the suspension into a ban, and back if `new.shown` says that the ban
/// was seen.
pub fn suspend(
    app: &App,
    actor: &Actor,
    via: Via,
    kind: Kind,
    name: &str,
    new: NewSuspension,
) -> Result<Outcome> {
    let ((suspension, without_admin), released) = app.platform_write_told(|tx| {
        require_instance_admin(tx, actor)?;
        let subject = find(tx, kind, name)?;
        let now = Timestamp::now();
        if new.ban && kind != Kind::User {
            return Err(Refusal::OnlyPeopleAreBanned.into());
        }
        if new.ban && new.until.is_some() {
            return Err(Error::invalid("until", "a ban has no end"));
        }
        if new.until.is_some_and(|until| until <= now) {
            return Err(Error::invalid("until", "must be a day to come"));
        }
        match kind {
            Kind::User => check_not_needed(tx, actor, &subject)?,
            Kind::Agent => check_not_deactivated(tx, &subject)?,
            Kind::Workspace => {}
        }
        let note = new.note.as_deref().map(str::trim);
        let suspension = Suspension {
            id: new_id(),
            ban: new.ban,
            reason: check_text("reason", &new.reason, REASON_MAX)?,
            note: match note.filter(|note| !note.is_empty()) {
                None => None,
                Some(note) => Some(check_text("note", note, REASON_MAX)?),
            },
            created_at: now,
            until: new.until,
            subject,
        };
        let subject = &suspension.subject;
        let previous = standing(tx, kind, &subject.id)?;
        match (&new.shown, &previous) {
            (Some(shown), previous) => check_shown(previous.as_ref(), shown)?,
            (None, Some(previous)) if previous.ban && !suspension.ban => {
                refuse_over_ban(tx, previous)?;
            }
            (None, _) => {}
        }
        // The one that stands, or one whose end has come.
        lift(tx, subject)?;
        tx.execute(
            &format!(
                "INSERT INTO suspensions ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"
            ),
            (
                &suspension.id,
                kind.as_str(),
                &subject.id,
                &subject.name,
                suspension.ban,
                &suspension.reason,
                &suspension.note,
                suspension.created_at,
                suspension.until,
            ),
        )?;
        let agents = match kind {
            Kind::Agent => vec![subject.id.clone()],
            Kind::User => query_all(
                tx,
                "SELECT id FROM agents WHERE created_by = ?1 AND deactivated_at IS NULL",
                [&subject.id],
                |row| row.get(0),
            )?,
            // Its agents stop with it, and their claims run out by themselves.
            Kind::Workspace => Vec::new(),
        };
        codes::end_of(tx, kind, &subject.id, None)?;
        for agent in &agents {
            // The log has it that feedme did it.
            let home: String = tx.query_row(
                "SELECT w.slug FROM agents a JOIN workspaces w ON w.id = a.workspace_id WHERE a.id = ?1",
                [agent],
                |row| row.get(0),
            )?;
            let access = Access::require(tx, &Actor::System, &home, Role::Admin)?;
            tx.release_all(&access, agent);
        }
        audit::append(
            tx,
            actor,
            via,
            NewEntry {
                action: if suspension.ban {
                    "banned"
                } else {
                    "suspended"
                },
                subject,
                reason: &suspension.reason,
                details: json!({
                    "reference": suspension.reference(),
                    "note": suspension.note,
                    "until": suspension.until,
                    "replaces": previous.as_ref().map(Suspension::reference),
                }),
            },
        )?;
        wake_streams(tx, subject)?;
        let without_admin = match kind {
            Kind::User => without_admin_in(tx, Some(&subject.id))?,
            _ => Vec::new(),
        };
        Ok((suspension, without_admin))
    })?;
    Ok(Outcome {
        suspension,
        claims_released: released.values().map(Vec::len).sum(),
        without_admin,
    })
}

/// Ends a suspension or a ban now. Agents go on with the tokens they have; a person logs in again.
/// `shown` is as in `NewSuspension`.
pub fn reinstate(
    app: &App,
    actor: &Actor,
    via: Via,
    kind: Kind,
    name: &str,
    reason: &str,
    shown: Option<&str>,
) -> Result<Subject> {
    app.platform_write(|tx| {
        require_instance_admin(tx, actor)?;
        let subject = find(tx, kind, name)?;
        let reason = check_text("reason", reason, REASON_MAX)?;
        let standing = standing(tx, kind, &subject.id)?.ok_or(Refusal::NotSuspended)?;
        if let Some(shown) = shown {
            check_shown(Some(&standing), shown)?;
        }
        lift(tx, &subject)?;
        let details = json!({ "reference": standing.reference(), "ban": standing.ban });
        audit::append(
            tx,
            actor,
            via,
            NewEntry {
                action: "reinstated",
                subject: &subject,
                reason: &reason,
                details,
            },
        )?;
        Ok(subject)
    })
}

fn lift(tx: &PlatformTx, subject: &Subject) -> Result<()> {
    tx.execute(
        "UPDATE suspensions SET lifted_at = ?1
         WHERE subject_type = ?2 AND subject_id = ?3 AND lifted_at IS NULL",
        (Timestamp::now(), subject.kind.as_str(), &subject.id),
    )?;
    Ok(())
}

/// The instance keeps somebody who can undo all this.
fn check_not_needed(tx: &PlatformTx, actor: &Actor, subject: &Subject) -> Result<()> {
    if actor.id() == Some(&subject.id) {
        return Err(Refusal::Yourself.into());
    }
    let sql = format!(
        "SELECT NOT is_admin OR EXISTS (
             SELECT 1 FROM users u WHERE u.is_admin AND u.id <> ?2 AND {})
         FROM users WHERE id = ?2",
        active_user("u.id")
    );
    let spare: bool = tx.query_row(&sql, (Timestamp::now(), &subject.id), |row| row.get(0))?;
    if spare {
        Ok(())
    } else {
        Err(Refusal::LastAdmin.into())
    }
}

fn check_not_deactivated(tx: &PlatformTx, subject: &Subject) -> Result<()> {
    let deactivated: bool = tx.query_row(
        "SELECT deactivated_at IS NOT NULL FROM agents WHERE id = ?1",
        [&subject.id],
        |row| row.get(0),
    )?;
    if deactivated {
        Err(Refusal::Deactivated.into())
    } else {
        Ok(())
    }
}

/// Has the event streams that this may reach check their credential again, now rather than at their
/// next heartbeat.
fn wake_streams(tx: &PlatformTx, subject: &Subject) -> Result<()> {
    let sql = match subject.kind {
        Kind::User => {
            "SELECT workspace_id FROM memberships WHERE user_id = ?1
             UNION SELECT workspace_id FROM agents WHERE created_by = ?1"
        }
        Kind::Agent => "SELECT workspace_id FROM agents WHERE id = ?1",
        Kind::Workspace => "SELECT ?1",
    };
    for workspace in query_all(tx, sql, [&subject.id], |row| row.get::<_, String>(0))? {
        tx.touch(&workspace);
    }
    Ok(())
}

// ---- What an admin sees ----

/// The suspensions that hold now, newest first.
pub fn list(app: &App, actor: &Actor, page: &PageRequest) -> Result<Page<Suspension>> {
    app.platform_read(|connection| {
        require_instance_admin(connection, actor)?;
        let rows = query_all(
            connection,
            &format!(
                "SELECT {COLUMNS} FROM suspensions
                 WHERE {STANDING} AND (?2 IS NULL OR id < ?2) ORDER BY id DESC LIMIT ?3"
            ),
            (Timestamp::now(), page.after::<String>()?, page.fetch()),
            from_row,
        )?;
        Ok(Page::build(rows, page, |suspension| suspension.id.clone()))
    })
}

/// The slugs of the workspaces that have no human admin who can act, 100 at most.
pub fn without_admin(app: &App, actor: &Actor) -> Result<Vec<String>> {
    app.platform_read(|connection| {
        require_instance_admin(connection, actor)?;
        without_admin_in(connection, None)
    })
}

/// Of all workspaces, or of those that `user_id` is an admin of.
fn without_admin_in(connection: &Connection, user_id: Option<&str>) -> Result<Vec<String>> {
    let sql = format!(
        "SELECT w.slug FROM workspaces w
         WHERE NOT EXISTS (SELECT 1 FROM memberships m
                 WHERE m.workspace_id = w.id AND m.role = 'admin' AND {})
           AND (?2 IS NULL OR EXISTS (SELECT 1 FROM memberships mine
                 WHERE mine.workspace_id = w.id AND mine.role = 'admin' AND mine.user_id = ?2))
         ORDER BY w.slug LIMIT 100",
        active_user("m.user_id")
    );
    query_all(connection, &sql, (Timestamp::now(), user_id), |row| {
        row.get(0)
    })
}

/// Somebody that a subject has to do with.
#[derive(Debug, Clone, Serialize)]
pub struct Related {
    pub subject: Subject,
    /// None for who answers for an agent of a workspace that they are no longer in.
    pub role: Option<Role>,
}

/// Who a subject is, for an admin who decides about it: names, roles and dates, never content.
#[derive(Debug, Clone, Serialize)]
pub struct About {
    pub subject: Subject,
    /// The name people see.
    pub name: String,
    pub is_admin: bool,
    pub created_at: Timestamp,
    pub deactivated_at: Option<Timestamp>,
    pub suspension: Option<Suspension>,
    /// Why an agent is stopped besides: who answers for it, or its workspace.
    pub stopped_by: Vec<Suspension>,
    pub people: Vec<Related>,
    pub workspaces: Vec<Related>,
    pub agents: Vec<Related>,
}

pub fn about(app: &App, actor: &Actor, kind: Kind, name: &str) -> Result<About> {
    const PEOPLE: &str = "SELECT u.id, u.username, m.role FROM memberships m
        JOIN users u ON u.id = m.user_id WHERE m.workspace_id = ?1 ORDER BY u.username LIMIT 200";
    const WORKSPACES: &str = "SELECT w.id, w.slug, m.role FROM memberships m
        JOIN workspaces w ON w.id = m.workspace_id WHERE m.user_id = ?1 ORDER BY w.slug LIMIT 200";
    const AGENTS: &str = "SELECT a.id, w.slug || '/' || a.name, a.role FROM agents a
        JOIN workspaces w ON w.id = a.workspace_id
        WHERE ?1 IN (a.created_by, a.workspace_id) AND a.deactivated_at IS NULL
        ORDER BY w.slug, a.name LIMIT 200";
    app.platform_read(|connection| {
        require_instance_admin(connection, actor)?;
        let subject = find(connection, kind, name)?;
        let related = |kind: Kind, sql: &str| {
            query_all(connection, sql, [&subject.id], |row| {
                Ok(Related {
                    subject: Subject {
                        kind,
                        id: row.get(0)?,
                        name: row.get(1)?,
                    },
                    role: row.get(2)?,
                })
            })
        };
        let (people, workspaces, agents) = match kind {
            Kind::User => (
                Vec::new(),
                related(Kind::Workspace, WORKSPACES)?,
                related(Kind::Agent, AGENTS)?,
            ),
            Kind::Workspace => (
                related(Kind::User, PEOPLE)?,
                Vec::new(),
                related(Kind::Agent, AGENTS)?,
            ),
            Kind::Agent => (
                related(
                    Kind::User,
                    "SELECT u.id, u.username, m.role FROM agents a
                     JOIN users u ON u.id = a.created_by
                     LEFT JOIN memberships m
                         ON m.user_id = u.id AND m.workspace_id = a.workspace_id
                     WHERE a.id = ?1",
                )?,
                related(
                    Kind::Workspace,
                    "SELECT w.id, w.slug, a.role FROM agents a
                     JOIN workspaces w ON w.id = a.workspace_id WHERE a.id = ?1",
                )?,
                Vec::new(),
            ),
        };
        let mut stopped_by = Vec::new();
        if kind == Kind::Agent {
            for other in people.iter().chain(&workspaces) {
                stopped_by.extend(standing(connection, other.subject.kind, &other.subject.id)?);
            }
        }
        let sql = match kind {
            Kind::User => {
                "SELECT display_name, is_admin, created_at, NULL FROM users WHERE id = ?1"
            }
            Kind::Agent => "SELECT name, 0, created_at, deactivated_at FROM agents WHERE id = ?1",
            Kind::Workspace => "SELECT name, 0, created_at, NULL FROM workspaces WHERE id = ?1",
        };
        let suspension = standing(connection, kind, &subject.id)?;
        Ok(connection.query_row(sql, [&subject.id], |row| {
            Ok(About {
                name: row.get(0)?,
                is_admin: row.get(1)?,
                created_at: row.get(2)?,
                deactivated_at: row.get(3)?,
                suspension,
                stopped_by,
                people,
                workspaces,
                agents,
                subject: subject.clone(),
            })
        })?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends_as_the_day_begins() {
        assert_eq!(
            parse_end(" 2026-12-30 ").unwrap().rfc3339(),
            "2026-12-30T00:00:00Z"
        );
        for wrong in ["", "tomorrow", "2026-13-01", "30/12/2026"] {
            assert!(parse_end(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn an_agent_is_told_to_stop() {
        let mut notice = Notice {
            subject: Kind::Agent,
            ban: false,
            reason: Some("It floods the board.".into()),
            until: Some(Timestamp(0)),
            reference: "abc".into(),
            contact: Some("abuse@example.org".into()),
        };
        assert_eq!(
            notice.to_string(),
            "this agent is suspended until 1970-01-01T00:00:00Z by the administrators of this server. \
             The reason: It floods the board. Stop here and tell your user. Do not retry, and do not \
             look for another way in: every call gets this answer. Your user can appeal: \
             abuse@example.org, with the reference abc"
        );
        notice.reason = None;
        notice.contact = None;
        assert!(!notice.to_string().contains("reason"));
    }
}
