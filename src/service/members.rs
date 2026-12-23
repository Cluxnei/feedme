//! Which users are in a workspace, and as what. A workspace always keeps a human admin.

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::json;

use super::access::{Access, Actor, Role};
use super::events::NewEvent;
use super::suspensions::Kind;
use super::{agents, codes, query_all, suspensions, tokens, users};
use crate::page::{Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Error, Result};

#[derive(Debug, Clone, Serialize)]
pub struct Member {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub role: Role,
    pub created_at: Timestamp,
}

pub fn list(app: &App, actor: &Actor, slug: &str, page: &PageRequest) -> Result<Page<Member>> {
    app.platform_read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let rows = query_all(
            connection,
            "SELECT u.id, u.username, u.display_name, m.role, m.created_at
             FROM memberships m JOIN users u ON u.id = m.user_id
             WHERE m.workspace_id = ?1 AND (?2 IS NULL OR u.username > ?2)
             ORDER BY u.username LIMIT ?3",
            (&access.workspace.id, page.after::<String>()?, page.fetch()),
            |row| {
                Ok(Member {
                    user_id: row.get(0)?,
                    username: row.get(1)?,
                    display_name: row.get(2)?,
                    role: row.get(3)?,
                    created_at: row.get(4)?,
                })
            },
        )?;
        Ok(Page::build(rows, page, |member| member.username.clone()))
    })
}

pub fn get(app: &App, actor: &Actor, slug: &str, username: &str) -> Result<Member> {
    app.platform_read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        // The same answer for someone who is elsewhere as for no one.
        let missing = || Error::NotFound("member");
        let user = users::find_by_username(connection, username)?.ok_or_else(missing)?;
        let (role, created_at) = role_of(connection, &access, &user.id)?.ok_or_else(missing)?;
        Ok(member(user, role, created_at))
    })
}

/// Who is an admin is for people to say, and for the operator: a token that got out must not be able to
/// change who can take it back.
fn refuse_agents(actor: &Actor) -> Result<()> {
    match actor {
        Actor::Agent { .. } => Err(Error::Forbidden(
            "only a person who is an admin gives or takes away the admin role of a person".into(),
        )),
        Actor::User { .. } | Actor::System => Ok(()),
    }
}

/// Adds an existing user, or changes their role. Setting the role they have changes nothing.
/// Whoever becomes a viewer has their agents let go of their cards.
pub fn set(app: &App, actor: &Actor, slug: &str, username: &str, role: Role) -> Result<Member> {
    put(app, actor, slug, username, role, true)
}

/// Changes the role of someone who is a member, and never adds anybody.
pub fn set_role(
    app: &App,
    actor: &Actor,
    slug: &str,
    username: &str,
    role: Role,
) -> Result<Member> {
    put(app, actor, slug, username, role, false)
}

fn put(
    app: &App,
    actor: &Actor,
    slug: &str,
    username: &str,
    role: Role,
    may_add: bool,
) -> Result<Member> {
    app.platform_write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Admin)?;
        let missing = || Error::NotFound(if may_add { "user" } else { "member" });
        let user = users::find_by_username(tx, username)?.ok_or_else(missing)?;
        let current = role_of(tx, &access, &user.id)?;
        if current.is_none() && !may_add {
            return Err(missing());
        }
        let now = Timestamp::now();
        if let Some((previous, created_at)) = current
            && previous == role
        {
            return Ok(member(user, role, created_at));
        }
        let was_admin = current.is_some_and(|(previous, _)| previous == Role::Admin);
        if was_admin || role == Role::Admin {
            refuse_agents(actor)?;
        }
        if was_admin {
            keep_an_admin(tx, &access, &user.id)?;
        }
        tx.execute(
            "INSERT INTO memberships (workspace_id, user_id, role, created_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (workspace_id, user_id) DO UPDATE SET role = excluded.role",
            (&access.workspace.id, &user.id, role, now),
        )?;
        // Their agents are viewers with them, and could neither complete nor release what they hold.
        if role < Role::Member {
            for (agent, _) in agents::of_user(tx, &access, &user.id)? {
                tx.release_all(&access, &agent);
            }
        }
        tx.record(
            &access,
            NewEvent {
                verb: if current.is_some() {
                    "role_changed"
                } else {
                    "added"
                },
                subject_type: "member",
                subject_id: &user.id,
                payload: json!({
                    "username": user.username,
                    "name": user.display_name,
                    "role": role,
                    "from": current.map(|(previous, _)| previous),
                }),
            },
        );
        let created_at = current.map_or(now, |(_, created_at)| created_at);
        Ok(member(user, role, created_at))
    })
}

/// What went with somebody who was removed.
#[derive(Debug, Serialize)]
pub struct Removed {
    /// The active agents that they answered for. None of them has a token any more.
    pub agents: Vec<StoppedAgent>,
}

#[derive(Debug, Serialize)]
pub struct StoppedAgent {
    pub name: String,
    /// The keys of the cards that it was working on. None are here if the workspace's file could not be written to:
    /// they are released once it can.
    pub released: Vec<String>,
}

/// Removes somebody, and stops the agents they created here: their tokens are revoked and their cards
/// released. The agents themselves stay, for an admin who wants one to give it a new token.
pub fn remove(app: &App, actor: &Actor, slug: &str, username: &str) -> Result<Removed> {
    let (stopped, mut released) = app.platform_write_told(|tx| {
        let access = Access::require(tx, actor, slug, Role::Admin)?;
        let missing = || Error::NotFound("member");
        let user = users::find_by_username(tx, username)?.ok_or_else(missing)?;
        let (role, _) = role_of(tx, &access, &user.id)?.ok_or_else(missing)?;
        if role == Role::Admin {
            refuse_agents(actor)?;
            keep_an_admin(tx, &access, &user.id)?;
        }
        let stopped = agents::of_user(tx, &access, &user.id)?;
        for (id, _) in &stopped {
            tokens::revoke_all(tx, id)?;
            tx.release_all(&access, id);
        }
        let names: Vec<&str> = stopped.iter().map(|(_, name)| name.as_str()).collect();
        tx.execute(
            "DELETE FROM memberships WHERE workspace_id = ?1 AND user_id = ?2",
            (&access.workspace.id, &user.id),
        )?;
        codes::end_of(tx, Kind::User, &user.id, Some(&access.workspace))?;
        tx.record(
            &access,
            NewEvent {
                verb: "removed",
                subject_type: "member",
                subject_id: &user.id,
                payload: json!({
                    "username": user.username, "name": user.display_name, "agents": names,
                }),
            },
        );
        Ok(stopped)
    })?;
    let agents = stopped.into_iter().map(|(id, name)| StoppedAgent {
        name,
        released: released.remove(&id).unwrap_or_default(),
    });
    Ok(Removed {
        agents: agents.collect(),
    })
}

fn member(user: users::User, role: Role, created_at: Timestamp) -> Member {
    Member {
        user_id: user.id,
        username: user.username,
        display_name: user.display_name,
        role,
        created_at,
    }
}

fn role_of(
    connection: &Connection,
    access: &Access,
    user_id: &str,
) -> Result<Option<(Role, Timestamp)>> {
    Ok(connection
        .query_row(
            "SELECT role, created_at FROM memberships WHERE workspace_id = ?1 AND user_id = ?2",
            (&access.workspace.id, user_id),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

fn keep_an_admin(connection: &Connection, access: &Access, leaving: &str) -> Result<()> {
    // One who is suspended cannot manage it.
    if suspensions::has_active_admin(connection, &access.workspace.id, leaving)? {
        Ok(())
    } else {
        Err(Error::Conflict(
            "a workspace needs at least one admin among its members".into(),
        ))
    }
}
