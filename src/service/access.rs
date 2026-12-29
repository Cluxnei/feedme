//! Who is acting, and what they may do where. `platform.db` alone says it.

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
    /// The operator at the command line, who holds the database files themselves. Never built from a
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

/// Somebody with their name, as a workspace's file remembers them (`WriteTx::remember`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Named {
    pub kind: String,
    /// None for the operator.
    pub id: Option<String>,
    /// A person's display name, or an agent's name.
    pub name: String,
    /// A person's.
    pub username: Option<String>,
}

impl Named {
    fn operator() -> Self {
        Self {
            kind: Actor::System.kind().into(),
            id: None,
            name: "system".into(),
            username: None,
        }
    }

    /// Whoever acts, by what the platform calls them now.
    fn of(connection: &Connection, actor: &Actor) -> Result<Option<Self>> {
        let (sql, id) = match actor {
            Actor::System => return Ok(Some(Self::operator())),
            Actor::User { id } => ("SELECT display_name, username FROM users WHERE id = ?1", id),
            Actor::Agent { id } => ("SELECT name, NULL FROM agents WHERE id = ?1", id),
        };
        Ok(connection
            .prepare_cached(sql)?
            .query_row([id], |row| {
                Ok(Self {
                    kind: actor.kind().into(),
                    id: Some(id.clone()),
                    name: row.get(0)?,
                    username: row.get(1)?,
                })
            })
            .optional()?)
    }
}

/// Proof that `actor` may act in `workspace` with at least the role that was asked for. Only the platform makes one,
/// and only with one is a workspace's file opened for somebody (`App::read`, `App::write`). Functions that touch a
/// workspace's rows take their ids from here, never from the caller.
#[derive(Debug, Clone)]
pub struct Access {
    pub actor: Actor,
    pub workspace: Workspace,
    pub role: Role,
    pub(crate) who: Named,
}

impl Access {
    /// For who decides something in the platform about a workspace, inside its transaction. What is in the
    /// workspace's own file comes through `App::read` and `App::write`, which ask here.
    pub(crate) fn require(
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
            who: Named::of(connection, actor)?.ok_or_else(hidden)?,
        })
    }

    /// For the event of a workspace's own creation, before anybody is in it.
    pub(super) fn of_creator(
        connection: &Connection,
        workspace: Workspace,
        actor: &Actor,
    ) -> Result<Self> {
        Ok(Self {
            actor: actor.clone(),
            workspace,
            role: Role::Admin,
            who: Named::of(connection, actor)?.ok_or(Error::NotFound("user"))?,
        })
    }

    /// For a task, whose decision was checked when it was taken: whoever took it may have left since.
    pub(super) fn of_task(workspace: Workspace, who: Named) -> Self {
        let actor = match (who.kind.as_str(), &who.id) {
            ("user", Some(id)) => Actor::user(id),
            ("agent", Some(id)) => Actor::agent(id),
            _ => Actor::System,
        };
        Self {
            actor,
            workspace,
            role: Role::Admin,
            who,
        }
    }

    /// What the rows of its file are of: their column is called `project_id`, but in `boards`, `pages`,
    /// `canvases` and `board_settings` that is a project (`service::projects`), and this is not to be compared with it.
    pub fn workspace_id(&self) -> &str {
        &self.workspace.id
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
