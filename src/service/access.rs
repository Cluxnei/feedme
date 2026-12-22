//! Who is acting, and what they may do where.

use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::suspensions;
use super::workspaces::{self, Workspace};
use crate::{Error, Result};

/// An authenticated identity. It carries no role: roles are read when a call is made, so a
/// demotion or a deactivation applies at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    User {
        id: String,
    },
    Agent {
        id: String,
    },
    /// The operator at the command line, who holds the database file itself. Never built from a
    /// request.
    System,
}

impl Actor {
    pub fn user(id: impl Into<String>) -> Self {
        Self::User { id: id.into() }
    }

    pub fn agent(id: impl Into<String>) -> Self {
        Self::Agent { id: id.into() }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::User { .. } => "user",
            Self::Agent { .. } => "agent",
            Self::System => "system",
        }
    }

    pub fn id(&self) -> Option<&str> {
        match self {
            Self::User { id } | Self::Agent { id } => Some(id),
            Self::System => None,
        }
    }
}

/// Ordered: each role can do everything the ones before it can.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, clap::ValueEnum,
)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Reads.
    Viewer,
    /// Reads and changes content.
    Member,
    /// Also manages members, agents and tokens.
    Admin,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Member => "member",
            Self::Admin => "admin",
        }
    }
}

impl ToSql for Role {
    fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
        self.as_str().to_sql(a)
    }
}

impl FromSql for Role {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "viewer" => Ok(Self::Viewer),
            "member" => Ok(Self::Member),
            "admin" => Ok(Self::Admin),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

/// Proof that `actor` may act in `workspace` with at least the role that was asked for. Functions
/// that touch a workspace's rows take their workspace id from here, never from the caller.
#[derive(Debug, Clone)]
pub struct Access {
    pub actor: Actor,
    pub workspace: Workspace,
    pub role: Role,
}

impl Access {
    /// Start every workspace-scoped service function with this, inside its transaction.
    pub fn require(
        connection: &Connection,
        actor: &Actor,
        slug: &str,
        needed: Role,
    ) -> Result<Self> {
        // The same answer for a workspace that does not exist and one the actor is not in.
        let hidden = || Error::NotFound("workspace");
        let workspace = workspaces::find(connection, slug)?.ok_or_else(hidden)?;
        let role = role_in(connection, actor, &workspace.id)?.ok_or_else(hidden)?;
        // The operator sets a suspended workspace right: names it another admin, say.
        if *actor != Actor::System {
            suspensions::refuse_actor(connection, actor)?;
            suspensions::refuse_workspace(connection, &workspace.id)?;
        }
        if role < needed {
            return Err(Error::Forbidden(format!(
                "this needs the {} role; you are a {}",
                needed.as_str(),
                role.as_str()
            )));
        }
        Ok(Self {
            actor: actor.clone(),
            workspace,
            role,
        })
    }
}

pub(super) fn role_in(
    connection: &Connection,
    actor: &Actor,
    workspace_id: &str,
) -> Result<Option<Role>> {
    match actor {
        Actor::System => Ok(Some(Role::Admin)),
        Actor::User { id } => role_of_user(connection, id, workspace_id),
        Actor::Agent { id } => {
            let found: Option<(Role, String)> = connection
                .prepare_cached(
                    "SELECT role, created_by FROM agents
                     WHERE id = ?1 AND workspace_id = ?2 AND deactivated_at IS NULL",
                )?
                .query_row((id, workspace_id), |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?;
            let Some((role, creator)) = found else {
                return Ok(None);
            };
            // Never more than the person who answers for it has now, and nothing once they are gone.
            let theirs = role_of_user(connection, &creator, workspace_id)?;
            Ok(theirs.map(|theirs| theirs.min(role)))
        }
    }
}

pub(super) fn role_of_user(
    connection: &Connection,
    user_id: &str,
    workspace_id: &str,
) -> Result<Option<Role>> {
    Ok(connection
        .prepare_cached("SELECT role FROM memberships WHERE user_id = ?1 AND workspace_id = ?2")?
        .query_row((user_id, workspace_id), |row| row.get(0))
        .optional()?)
}

/// Creating users and workspaces, and what is done about abuse: instance admins and the operator.
/// Never an agent, whoever it answers to.
pub fn require_instance_admin(connection: &Connection, actor: &Actor) -> Result<()> {
    suspensions::refuse_actor(connection, actor)?;
    let allowed = match actor {
        Actor::System => true,
        Actor::Agent { .. } => false,
        Actor::User { id } => connection
            .query_row("SELECT is_admin FROM users WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?
            .unwrap_or(false),
    };
    if allowed {
        Ok(())
    } else {
        Err(Error::Forbidden("this needs an instance admin".into()))
    }
}
