//! Agents: identities that live in one workspace and act through API tokens.

use rusqlite::{Connection, OptionalExtension, Row};
use serde::Serialize;
use serde_json::json;

use super::access::{Access, Actor, Role, role_in, role_of_user};
use super::board::claims;
use super::events::NewEvent;
use super::search::Entry;
use super::{check_handle, new_id, query_all, tokens};
use crate::db::WriteTx;
use crate::page::{self, Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Error, Result};

#[derive(Debug, Clone, Serialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
    /// The most it may do. It never has more than the role that `created_by` has now.
    pub role: Role,
    /// The id of the user accountable for it.
    pub created_by: String,
    pub created_at: Timestamp,
    /// Set once, and for good: a deactivated agent only remains as the author of what it did.
    pub deactivated_at: Option<Timestamp>,
    /// Its last authenticated call, to within a minute. None until it has connected.
    pub last_seen_at: Option<Timestamp>,
}

/// Of a query `FROM agents`.
const COLUMNS: &str = "id, name, role, created_by, created_at, deactivated_at,
    (SELECT max(t.last_used_at) FROM agent_tokens t WHERE t.agent_id = agents.id)";

fn from_row(row: &Row) -> rusqlite::Result<Agent> {
    Ok(Agent {
        id: row.get(0)?,
        name: row.get(1)?,
        role: row.get(2)?,
        created_by: row.get(3)?,
        created_at: row.get(4)?,
        deactivated_at: row.get(5)?,
        last_seen_at: row.get(6)?,
    })
}

/// Finds an agent of the workspace by id or name.
pub(super) fn find(connection: &Connection, access: &Access, id_or_name: &str) -> Result<Agent> {
    let sql =
        format!("SELECT {COLUMNS} FROM agents WHERE workspace_id = ?1 AND (id = ?2 OR name = ?2)");
    connection
        .query_row(&sql, (&access.workspace.id, id_or_name), from_row)
        .optional()?
        .ok_or(Error::NotFound("agent"))
}

/// Like `find`, refusing an agent that was deactivated.
pub(super) fn find_active(
    connection: &Connection,
    access: &Access,
    id_or_name: &str,
) -> Result<Agent> {
    let agent = find(connection, access, id_or_name)?;
    if agent.deactivated_at.is_some() {
        return Err(Error::Conflict("this agent was deactivated".into()));
    }
    Ok(agent)
}

/// The agent behind an actor, with the role it has now, and its workspace's slug.
pub fn current(app: &App, actor: &Actor) -> Result<Option<(Agent, String)>> {
    let Actor::Agent { id } = actor else {
        return Ok(None);
    };
    app.read(|connection| {
        let found: Option<(Agent, String, String)> = connection
            .query_row(
                &format!(
                    "SELECT {COLUMNS}, (SELECT slug FROM workspaces WHERE id = workspace_id), workspace_id
                     FROM agents WHERE id = ?1"
                ),
                [id],
                |row| Ok((from_row(row)?, row.get(7)?, row.get(8)?)),
            )
            .optional()?;
        let Some((agent, slug, workspace_id)) = found else {
            return Ok(None);
        };
        let role = role_in(connection, actor, &workspace_id)?;
        Ok(role.map(|role| (Agent { role, ..agent }, slug)))
    })
}

pub fn list(app: &App, actor: &Actor, slug: &str, page: &PageRequest) -> Result<Page<Agent>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let rows = query_all(
            connection,
            &format!(
                "SELECT {COLUMNS} FROM agents
                 WHERE workspace_id = ?1 AND (?2 IS NULL OR name > ?2) ORDER BY name LIMIT ?3"
            ),
            (&access.workspace.id, page.after::<String>()?, page.fetch()),
            from_row,
        )?;
        Ok(Page::build(rows, page, |agent| agent.name.clone()))
    })
}

/// The cursor of the page of `list` that has this agent, for who follows the pages of the usual size from
/// the first one. None: it is on that one.
pub fn cursor_to(app: &App, actor: &Actor, slug: &str, agent: &Agent) -> Result<Option<String>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let workspace = &access.workspace.id;
        let earlier: i64 = connection.query_row(
            "SELECT count(*) FROM agents WHERE workspace_id = ?1 AND name < ?2",
            (workspace, &agent.name),
            |row| row.get(0),
        )?;
        let limit = PageRequest::default().limit() as i64;
        let before = earlier / limit * limit;
        if before == 0 {
            return Ok(None);
        }
        let last: String = connection.query_row(
            "SELECT name FROM agents WHERE workspace_id = ?1 ORDER BY name LIMIT 1 OFFSET ?2",
            (workspace, before - 1),
            |row| row.get(0),
        )?;
        Ok(Some(page::cursor(&last)))
    })
}

pub fn get(app: &App, actor: &Actor, slug: &str, id_or_name: &str) -> Result<Agent> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        find(connection, &access, id_or_name)
    })
}

/// The user who answers for what the actor of `access` creates: themselves, or an agent's own.
pub(super) fn accountable(connection: &Connection, access: &Access) -> Result<String> {
    match &access.actor {
        Actor::User { id } => Ok(id.clone()),
        Actor::Agent { id } => Ok(find(connection, access, id)?.created_by),
        Actor::System => Err(Error::Forbidden("an agent is created by a user".into())),
    }
}

/// Has the actor of `access` answer for an agent whose person left the workspace. One whose person is still
/// there, suspended or not, stays theirs.
pub(super) fn adopt_if_left(tx: &WriteTx, access: &Access, agent: &Agent) -> Result<()> {
    if role_of_user(tx, &agent.created_by, &access.workspace.id)?.is_some() {
        return Ok(());
    }
    let created_by = accountable(tx, access)?;
    // One from before the person left would be theirs to use again. Removing somebody revokes them, but
    // did not always.
    tokens::revoke_all(tx, &agent.id)?;
    tx.execute(
        "UPDATE agents SET created_by = ?1 WHERE id = ?2",
        (&created_by, &agent.id),
    )?;
    Ok(())
}

/// The active agents that a user answers for, as (id, name).
pub(super) fn of_user(
    connection: &Connection,
    access: &Access,
    user_id: &str,
) -> Result<Vec<(String, String)>> {
    query_all(
        connection,
        "SELECT id, name FROM agents
         WHERE workspace_id = ?1 AND created_by = ?2 AND deactivated_at IS NULL ORDER BY name",
        (&access.workspace.id, user_id),
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

/// Creates an agent. A user answers for the agents they create; an admin agent can create others,
/// and its own user answers for those too.
pub fn create(app: &App, actor: &Actor, slug: &str, name: &str, role: Role) -> Result<Agent> {
    app.write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Admin)?;
        insert(tx, &access, name, role)
    })
}

/// `create`, for who has checked that the actor is an admin.
pub(super) fn insert(tx: &WriteTx, access: &Access, name: &str, role: Role) -> Result<Agent> {
    check_handle("name", name)?;
    let created_by = accountable(tx, access)?;
    let agent = Agent {
        id: new_id(),
        name: name.to_owned(),
        role,
        created_by,
        created_at: Timestamp::now(),
        deactivated_at: None,
        last_seen_at: None,
    };
    tx.execute(
        "INSERT INTO agents (id, workspace_id, name, role, created_by, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (
            &agent.id,
            &access.workspace.id,
            &agent.name,
            agent.role,
            &agent.created_by,
            agent.created_at,
        ),
    )
    .map_err(|error| Error::on_duplicate(error, "this workspace has an agent with this name"))?;
    tx.index(
        access,
        Entry {
            kind: "agent",
            subject_id: &agent.id,
            title: &agent.name,
            body: "",
        },
    )?;
    tx.record(
        access,
        NewEvent {
            verb: "created",
            subject_type: "agent",
            subject_id: &agent.id,
            payload: json!({ "name": agent.name, "role": agent.role }),
        },
    )?;
    Ok(agent)
}

/// Changes the most that an agent may do. One that becomes a viewer lets go of its cards, which it could
/// neither complete nor release any more.
pub fn set_role(
    app: &App,
    actor: &Actor,
    slug: &str,
    id_or_name: &str,
    role: Role,
) -> Result<Agent> {
    app.write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Admin)?;
        let agent = find_active(tx, &access, id_or_name)?;
        if agent.role != role {
            tx.execute(
                "UPDATE agents SET role = ?1 WHERE id = ?2",
                (role, &agent.id),
            )?;
            if role < Role::Member {
                claims::release_all(tx, &access, &agent.id)?;
            }
            tx.record(
                &access,
                NewEvent {
                    verb: "role_changed",
                    subject_type: "agent",
                    subject_id: &agent.id,
                    payload: json!({ "name": agent.name, "role": role, "from": agent.role }),
                },
            )?;
        }
        Ok(Agent { role, ..agent })
    })
}

/// Ends an agent: it can never act again, all its tokens are revoked, and its cards are released.
pub fn deactivate(app: &App, actor: &Actor, slug: &str, id_or_name: &str) -> Result<()> {
    app.write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Admin)?;
        let agent = find_active(tx, &access, id_or_name)?;
        let now = Timestamp::now();
        tx.execute(
            "UPDATE agents SET deactivated_at = ?1 WHERE id = ?2",
            (now, &agent.id),
        )?;
        tokens::revoke_all(tx, &agent.id)?;
        claims::release_all(tx, &access, &agent.id)?;
        tx.unindex(&access, "agent", &agent.id)?;
        tx.record(
            &access,
            NewEvent {
                verb: "deactivated",
                subject_type: "agent",
                subject_id: &agent.id,
                payload: json!({ "name": agent.name }),
            },
        )?;
        Ok(())
    })
}
