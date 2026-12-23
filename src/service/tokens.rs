//! Agent API tokens. Stored hashed: the token itself exists only in the answer that creates it.

use rusqlite::{Connection, OptionalExtension, Row};
use serde::Serialize;
use serde_json::json;

use super::access::{Access, Actor, Named, Role};
use super::agents::Agent;
use super::events::NewEvent;
use super::{agents, auth, check_text, new_id, query_all};
use crate::db::PlatformTx;
use crate::page::{Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Error, Result};

#[derive(Debug, Clone, Serialize)]
pub struct Token {
    pub id: String,
    pub agent_id: String,
    pub label: String,
    /// The first characters of the token, to recognise it by.
    pub prefix: String,
    pub created_at: Timestamp,
    pub revoked_at: Option<Timestamp>,
    /// The last call made with it, to within a minute. None: it was never used.
    pub last_used_at: Option<Timestamp>,
}

#[derive(Serialize)]
pub struct CreatedToken {
    #[serde(flatten)]
    pub token: Token,
    /// The token. Shown this once.
    pub secret: String,
}

const COLUMNS: &str = "id, agent_id, label, prefix, created_at, revoked_at, last_used_at";

fn from_row(row: &Row) -> rusqlite::Result<Token> {
    Ok(Token {
        id: row.get(0)?,
        agent_id: row.get(1)?,
        label: row.get(2)?,
        prefix: row.get(3)?,
        created_at: row.get(4)?,
        revoked_at: row.get(5)?,
        last_used_at: row.get(6)?,
    })
}

/// Creates a token. For an agent whose creator left the workspace, whoever creates it takes their place:
/// they answer for the agent from then on, and the new token is its only one.
pub fn create(
    app: &App,
    actor: &Actor,
    slug: &str,
    agent: &str,
    label: &str,
) -> Result<CreatedToken> {
    app.platform_write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Admin)?;
        let agent = agents::find_active(tx, &access, agent)?;
        insert(tx, &access, &agent, label)
    })
}

/// Creates a token like this one, by its label, and revokes this one, at once.
pub fn replace(
    app: &App,
    actor: &Actor,
    slug: &str,
    agent: &str,
    token_id: &str,
) -> Result<CreatedToken> {
    app.platform_write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Admin)?;
        let agent = agents::find_active(tx, &access, agent)?;
        let old = find(tx, &agent, token_id)?;
        end(tx, &access, &agent, &old, Ended::Revoked)?;
        insert(tx, &access, &agent, &old.label)
    })
}

/// `create`, for who has checked that the actor is an admin. Every way to a new token comes through here,
/// so here is where an agent whose person left gets another.
pub(super) fn insert(
    tx: &PlatformTx,
    access: &Access,
    agent: &Agent,
    label: &str,
) -> Result<CreatedToken> {
    agents::adopt_if_left(tx, access, agent)?;
    let secret = format!("fdm_{}", auth::new_secret()?);
    let token = Token {
        id: new_id(),
        agent_id: agent.id.clone(),
        label: check_text("label", label, 80)?,
        prefix: secret[..10].to_owned(),
        created_at: Timestamp::now(),
        revoked_at: None,
        last_used_at: None,
    };
    tx.execute(
        "INSERT INTO agent_tokens (id, agent_id, label, token_hash, prefix, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (
            &token.id,
            &token.agent_id,
            &token.label,
            auth::hash_secret(&secret),
            &token.prefix,
            token.created_at,
        ),
    )?;
    tx.record(
        access,
        NewEvent {
            verb: "created",
            subject_type: "token",
            subject_id: &token.id,
            payload: json!({
                "agent_id": token.agent_id, "agent": agent.name, "label": token.label,
            }),
        },
    );
    Ok(CreatedToken { token, secret })
}

/// Revokes every token of an agent, for a change that says so in its own event.
pub(super) fn revoke_all(tx: &PlatformTx, agent_id: &str) -> Result<()> {
    tx.execute(
        "UPDATE agent_tokens SET revoked_at = ?1 WHERE agent_id = ?2 AND revoked_at IS NULL",
        (Timestamp::now(), agent_id),
    )?;
    Ok(())
}

pub(super) fn find(connection: &Connection, agent: &Agent, id: &str) -> Result<Token> {
    let sql = format!("SELECT {COLUMNS} FROM agent_tokens WHERE id = ?1 AND agent_id = ?2");
    connection
        .query_row(&sql, (id, &agent.id), from_row)
        .optional()?
        .ok_or(Error::NotFound("token"))
}

/// The tokens that work, newest first: one agent's, or everyone's in the workspace.
pub(super) fn working(
    connection: &Connection,
    access: &Access,
    agent: Option<&Agent>,
) -> Result<Vec<Token>> {
    query_all(
        connection,
        &format!(
            "SELECT {COLUMNS} FROM agent_tokens
             WHERE agent_id IN (SELECT id FROM agents WHERE workspace_id = ?1)
               AND (?2 IS NULL OR agent_id = ?2) AND revoked_at IS NULL ORDER BY id DESC"
        ),
        (&access.workspace.id, agent.map(|agent| &agent.id)),
        from_row,
    )
}

/// Newest first, revoked ones included.
pub fn list(
    app: &App,
    actor: &Actor,
    slug: &str,
    agent: &str,
    page: &PageRequest,
) -> Result<Page<Token>> {
    app.platform_read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Admin)?;
        let agent = agents::find(connection, &access, agent)?;
        let rows = query_all(
            connection,
            &format!(
                "SELECT {COLUMNS} FROM agent_tokens
                 WHERE agent_id = ?1 AND (?2 IS NULL OR id < ?2) ORDER BY id DESC LIMIT ?3"
            ),
            (&agent.id, page.after::<String>()?, page.fetch()),
            from_row,
        )?;
        Ok(Page::build(rows, page, |token| token.id.clone()))
    })
}

/// One token of an agent, revoked or not.
pub fn get(app: &App, actor: &Actor, slug: &str, agent: &str, token_id: &str) -> Result<Token> {
    app.platform_read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Admin)?;
        let agent = agents::find(connection, &access, agent)?;
        find(connection, &agent, token_id)
    })
}

/// Every token that works in the workspace, newest first.
pub fn list_working(app: &App, actor: &Actor, slug: &str) -> Result<Vec<Token>> {
    app.platform_read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Admin)?;
        working(connection, &access, None)
    })
}

/// Revokes a token at once, open event streams included. Revoking it again changes nothing.
pub fn revoke(app: &App, actor: &Actor, slug: &str, agent: &str, token_id: &str) -> Result<()> {
    app.platform_write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Admin)?;
        let agent = agents::find(tx, &access, agent)?;
        let token = find(tx, &agent, token_id)?;
        end(tx, &access, &agent, &token, Ended::Revoked)
    })
}

/// What ended a token.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Ended {
    /// Somebody, who meant it.
    Revoked,
    /// Another way to connect the agent, made in place of this one, which nothing had used.
    ByNew,
    /// The agent, by connecting with the code that was shown beside it, before anything used it.
    ByCode,
}

/// `revoke`, for who has checked that the actor is an admin.
pub(super) fn end(
    tx: &PlatformTx,
    access: &Access,
    agent: &Agent,
    token: &Token,
    ended: Ended,
) -> Result<()> {
    if token.revoked_at.is_some() {
        return Ok(());
    }
    tx.execute(
        "UPDATE agent_tokens SET revoked_at = ?1 WHERE id = ?2",
        (Timestamp::now(), &token.id),
    )?;
    // Whoever takes an agent's access back means what was about to become access, too.
    tx.execute("DELETE FROM agent_codes WHERE agent_id = ?1", [&agent.id])?;
    let mut payload = json!({
        "agent_id": agent.id, "agent": agent.name, "label": token.label,
    });
    // Events from before 1.2.0 never have it.
    match ended {
        Ended::Revoked => {}
        Ended::ByNew => payload["ended_by"] = "new".into(),
        Ended::ByCode => payload["ended_by"] = "code".into(),
    }
    let event = NewEvent {
        verb: "revoked",
        subject_type: "token",
        subject_id: &token.id,
        payload,
    };
    if ended == Ended::ByCode {
        // Whoever gave the code out did nothing now.
        let by_agent = Access {
            actor: Actor::agent(&agent.id),
            workspace: access.workspace.clone(),
            role: access.role,
            who: Named {
                kind: "agent".into(),
                id: Some(agent.id.clone()),
                name: agent.name.clone(),
                username: None,
            },
        };
        tx.tell(&by_agent, event);
    } else {
        tx.record(access, event);
    }
    Ok(())
}
