//! Who is in a workspace, asked by the functions that write its content: the platform says it, by name or id, and only
//! about the workspace of the `Access` in hand. A workspace's own file only remembers how people were called.

use rusqlite::{Connection, OptionalExtension};

use super::access::{Access, Named};
use super::suspensions::{Kind, not_suspended};
use super::{board::Person, query_all};
use crate::db::WriteTx;
use crate::time::Timestamp;
use crate::{App, Error, Result};

impl WriteTx<'_> {
    /// Keeps how somebody is called now, for what this file says of them. Before the first row that names them.
    pub(crate) fn remember(&self, who: &Named) -> Result<()> {
        let Some(id) = &who.id else {
            return Ok(());
        };
        self.prepare_cached(
            "INSERT INTO actors (id, kind, name, username) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, username = excluded.username
             WHERE name <> excluded.name OR username IS NOT excluded.username",
        )?
        .execute((id, &who.kind, &who.name, &who.username))?;
        Ok(())
    }
}

/// A current member or active agent of the workspace, by id or name: an agent's, or a user's username or display
/// name, which is the one that answers show.
pub(super) fn find(
    app: &App,
    access: &Access,
    field: &'static str,
    reference: &str,
) -> Result<Named> {
    let mut found = app.platform_read(|db| {
        query_all(
            db,
            "SELECT 'user', u.id, u.display_name, u.username FROM users u
             JOIN memberships m ON m.user_id = u.id AND m.workspace_id = ?1
             WHERE u.id = ?2 OR u.username = ?2 OR u.display_name = ?2
             UNION ALL
             SELECT 'agent', id, name, NULL FROM agents
             WHERE workspace_id = ?1 AND deactivated_at IS NULL AND (id = ?2 OR name = ?2)",
            (&access.workspace.id, reference),
            |row| {
                Ok(Named {
                    kind: row.get(0)?,
                    id: Some(row.get(1)?),
                    name: row.get(2)?,
                    username: row.get(3)?,
                })
            },
        )
    })?;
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

impl From<Named> for Person {
    fn from(who: Named) -> Self {
        Self {
            kind: who.kind,
            id: who.id.unwrap_or_default(),
            name: who.name,
        }
    }
}

/// The name of an agent of the workspace, deactivated or not, or of one of its people.
pub(super) fn name_of(app: &App, access: &Access, id: &str) -> Result<Option<(String, String)>> {
    app.platform_read(|db| {
        Ok(db
            .query_row(
                "SELECT 'agent', name FROM agents WHERE workspace_id = ?1 AND id = ?2
                 UNION ALL
                 SELECT 'user', u.display_name FROM users u
                 JOIN memberships m ON m.user_id = u.id AND m.workspace_id = ?1 WHERE u.id = ?2",
                (&access.workspace.id, id),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    })
}

/// The ids of who still is around to do what is assigned to them, as JSON: the workspace's people, and its agents. An
/// agent whose person left is not, as `access::role_in` has it, nor is one that is suspended, by itself or with its
/// person, for as long as that holds. A suspended person still is.
pub(super) fn around(app: &App, access: &Access) -> Result<String> {
    let ids: Vec<String> = app.platform_read(|db| around_in(db, &access.workspace.id))?;
    serde_json::to_string(&ids).map_err(Error::internal)
}

fn around_in(connection: &Connection, workspace_id: &str) -> Result<Vec<String>> {
    let agent_goes_on = not_suspended(Kind::Agent, "a.id", "?2");
    let person_goes_on = not_suspended(Kind::User, "a.created_by", "?2");
    let sql = format!(
        "SELECT user_id FROM memberships WHERE workspace_id = ?1
         UNION ALL
         SELECT a.id FROM agents a JOIN memberships m
           ON m.workspace_id = a.workspace_id AND m.user_id = a.created_by
         WHERE a.workspace_id = ?1 AND a.deactivated_at IS NULL
           AND {agent_goes_on} AND {person_goes_on}"
    );
    query_all(connection, &sql, (workspace_id, Timestamp::now()), |row| {
        row.get(0)
    })
}
