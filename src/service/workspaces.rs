//! Workspaces isolate everything: whatever has a workspace id is only reachable through `Access`.

use rusqlite::{Connection, OptionalExtension, Row};
use serde::Serialize;
use serde_json::json;

use super::access::{Access, Actor, Role, require_instance_admin, role_in};
use super::events::{NewEvent, append};
use super::{check_handle, check_text, new_id, query_all};
use crate::page::{Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Error, Language, Result};

#[derive(Debug, Clone, Serialize)]
pub struct Workspace {
    pub id: String,
    pub slug: String,
    pub name: String,
    /// Of the columns that its new boards start with.
    pub language: Language,
    pub created_at: Timestamp,
}

fn from_row(row: &Row) -> rusqlite::Result<Workspace> {
    Ok(Workspace {
        id: row.get(0)?,
        slug: row.get(1)?,
        name: row.get(2)?,
        language: row.get(3)?,
        created_at: row.get(4)?,
    })
}

/// Unchecked: only for `Access::require`.
pub(super) fn find(connection: &Connection, slug: &str) -> Result<Option<Workspace>> {
    Ok(connection
        .prepare_cached(
            "SELECT id, slug, name, language, created_at FROM workspaces WHERE slug = ?1",
        )?
        .query_row([slug], from_row)
        .optional()?)
}

/// Creates a workspace. A user who creates one becomes its first admin.
pub fn create(
    app: &App,
    actor: &Actor,
    slug: &str,
    name: &str,
    language: Language,
) -> Result<Workspace> {
    app.write(|tx| {
        require_instance_admin(tx, actor)?;
        check_handle("slug", slug)?;
        // It would have a board with no columns.
        if language.is_made_up() {
            return Err(Error::invalid(
                "language",
                "this language is only for tests",
            ));
        }
        let workspace = Workspace {
            id: new_id(),
            slug: slug.to_owned(),
            name: check_text("name", name, 80)?,
            language,
            created_at: Timestamp::now(),
        };
        tx.execute(
            "INSERT INTO workspaces (id, slug, name, language, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            (
                &workspace.id,
                &workspace.slug,
                &workspace.name,
                workspace.language,
                workspace.created_at,
            ),
        )
        .map_err(|error| Error::on_duplicate(error, "this slug is taken"))?;
        if let Actor::User { id } = actor {
            tx.execute(
                "INSERT INTO memberships (workspace_id, user_id, role, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                (&workspace.id, id, Role::Admin, workspace.created_at),
            )?;
        }
        let event = NewEvent {
            verb: "created",
            subject_type: "workspace",
            subject_id: &workspace.id,
            payload: json!({ "slug": workspace.slug, "name": workspace.name }),
        };
        append(tx, actor, Some(&workspace.id), event)?;
        Ok(workspace)
    })
}

pub fn get(app: &App, actor: &Actor, slug: &str) -> Result<Access> {
    app.read(|connection| Access::require(connection, actor, slug, Role::Viewer))
}

/// Renaming to the name it has changes nothing.
pub fn rename(app: &App, actor: &Actor, slug: &str, name: &str) -> Result<Workspace> {
    app.write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Admin)?;
        let name = check_text("name", name, 80)?;
        if name == access.workspace.name {
            return Ok(access.workspace);
        }
        tx.execute(
            "UPDATE workspaces SET name = ?1 WHERE id = ?2",
            (&name, &access.workspace.id),
        )?;
        tx.record(
            &access,
            NewEvent {
                verb: "renamed",
                subject_type: "workspace",
                subject_id: &access.workspace.id,
                payload: json!({ "from": access.workspace.name, "name": name }),
            },
        )?;
        Ok(Workspace {
            name,
            ..access.workspace
        })
    })
}

/// The workspaces the actor is in: a user's memberships, or an agent's own.
pub fn list(app: &App, actor: &Actor, page: &PageRequest) -> Result<Page<Workspace>> {
    app.read(|connection| {
        // An agent whose person left is in none, as `Access` says too.
        if let Actor::Agent { id } = actor {
            let home: Option<String> = connection
                .prepare_cached("SELECT workspace_id FROM agents WHERE id = ?1")?
                .query_row([id], |row| row.get(0))
                .optional()?;
            let role = home.map(|home| role_in(connection, actor, &home));
            if role.transpose()?.flatten().is_none() {
                return Ok(Page::build(Vec::new(), page, |_: &Workspace| ()));
            }
        }
        let rows = query_all(
            connection,
            "SELECT w.id, w.slug, w.name, w.language, w.created_at FROM workspaces w
             WHERE (?1 IS NULL OR w.slug > ?1) AND (
                 ?2 = 'system'
                 OR (?2 = 'user' AND w.id IN
                     (SELECT workspace_id FROM memberships WHERE user_id = ?3))
                 OR (?2 = 'agent' AND w.id IN
                     (SELECT workspace_id FROM agents WHERE id = ?3 AND deactivated_at IS NULL)))
             ORDER BY w.slug LIMIT ?4",
            (
                page.after::<String>()?,
                actor.kind(),
                actor.id(),
                page.fetch(),
            ),
            from_row,
        )?;
        Ok(Page::build(rows, page, |workspace| workspace.slug.clone()))
    })
}
