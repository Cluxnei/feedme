//! One-time codes: what goes into a conversation instead of a token. The command line exchanges one
//! for a token of its own, once and within minutes, so what stays in the conversation is worth nothing.

use rusqlite::OptionalExtension;
use serde::Serialize;

use super::access::{Access, Actor, Role};
use super::agents::{self, Agent};
use super::tokens::{self, CreatedToken, Ended};
use super::workspaces::Workspace;
use super::{auth, connect, suspensions, throttle};
use crate::db::PlatformTx;
use crate::time::Timestamp;
use crate::{App, Error, Result};

pub const MINUTES: i64 = 10;
/// The label of the tokens that come out of codes.
pub const LABEL: &str = "cli";

/// Exchanges from one address in the throttle's window, those that work not counted.
const ATTEMPTS: usize = 10;

#[derive(Serialize)]
pub struct Code {
    /// Shown this once.
    pub code: String,
    pub expires_at: Timestamp,
}

pub fn create(app: &App, actor: &Actor, slug: &str, agent: &str) -> Result<Code> {
    app.platform_write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Admin)?;
        let agent = agents::find_active(tx, &access, agent)?;
        // Here, to an admin, and not to whoever has a code: a suspension ends the codes there are, and
        // `exchange` has one answer for all that do not work.
        suspensions::refuse_connecting(tx, &access, &agent)?;
        insert(tx, &access, &agent)
    })
}

/// `create`, for who has checked that the actor is an admin.
pub(super) fn insert(tx: &PlatformTx, access: &Access, agent: &Agent) -> Result<Code> {
    let now = Timestamp::now();
    tx.execute("DELETE FROM agent_codes WHERE expires_at <= ?1", [now])?;
    let code = Code {
        code: format!("fdc_{}", auth::random_text::<16>()?),
        expires_at: now.plus_seconds(MINUTES * 60),
    };
    let actor_id = access
        .actor
        .id()
        .ok_or_else(|| Error::Forbidden("a code is created by a user or an agent".into()))?;
    tx.execute(
        "INSERT INTO agent_codes (code_hash, agent_id, actor_kind, actor_id, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (
            auth::hash_secret(&code.code),
            &agent.id,
            access.actor.kind(),
            actor_id,
            now,
            code.expires_at,
        ),
    )?;
    Ok(code)
}

/// Ends the codes that a person, an agent or a workspace has to do with, as they leave or are suspended:
/// those that they or their agents made, and those for them. In one workspace, or in all of them. Coming
/// back, or being reinstated, does not bring them back.
pub(super) fn end_of(
    tx: &PlatformTx,
    kind: suspensions::Kind,
    id: &str,
    workspace: Option<&Workspace>,
) -> Result<()> {
    tx.execute(
        "DELETE FROM agent_codes
         WHERE (?3 IS NULL OR agent_id IN (SELECT id FROM agents WHERE workspace_id = ?3))
           AND ((?1 = 'agent' AND ?2 IN (agent_id, actor_id))
             OR (?1 = 'user' AND (actor_id = ?2
                 OR actor_id IN (SELECT id FROM agents WHERE created_by = ?2)
                 OR agent_id IN (SELECT id FROM agents WHERE created_by = ?2)))
             OR (?1 = 'workspace'
                 AND agent_id IN (SELECT id FROM agents WHERE workspace_id = ?2)))",
        (kind.as_str(), id, workspace.map(|workspace| &workspace.id)),
    )?;
    Ok(())
}

/// Turns a code into a token. It takes no actor: having the code is the permission, and what it
/// allows is what whoever made it still may do. A wrong, a used and an expired one get one answer.
/// `client` is the address it came from, which attempts are counted against.
pub fn exchange(app: &App, code: &str, client: &str) -> Result<CreatedToken> {
    // A failure counts as a refused login of the address. It holds nothing up: the throttle does that.
    let network = throttle::network(client);
    app.code_throttle()
        .count(&network, ATTEMPTS)
        .inspect_err(|_| app.usage().failed_login(None, client, true))?;
    let token = app.platform_write(|tx| {
        let found: Option<(String, String, String, String)> = tx
            .query_row(
                "DELETE FROM agent_codes WHERE code_hash = ?1 AND expires_at > ?2
                 RETURNING agent_id, actor_kind, actor_id,
                     (SELECT w.slug FROM agents a JOIN workspaces w ON w.id = a.workspace_id
                      WHERE a.id = agent_id)",
                (auth::hash_secret(code.trim()), Timestamp::now()),
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let (agent, kind, id, slug) = found.ok_or_else(refused)?;
        let actor = match kind.as_str() {
            "user" => Actor::user(id),
            _ => Actor::agent(id),
        };
        let gone = |error| match error {
            Error::Internal(_) => error,
            _ => refused(),
        };
        let access = Access::require(tx, &actor, &slug, Role::Admin).map_err(gone)?;
        let agent = agents::find_active(tx, &access, &agent).map_err(gone)?;
        // First, so that what is asked next is of who answers for it from now on.
        agents::adopt_if_left(tx, &access, &agent).map_err(gone)?;
        // Whoever made it may, and the agent may not: it, or who answers for it, is suspended.
        suspensions::refuse_actor(tx, &Actor::agent(&agent.id)).map_err(gone)?;
        // It came with a token, for the other way to connect. That was not the way taken.
        connect::end_unused(tx, &access, &agent, Ended::ByCode)?;
        tokens::insert(tx, &access, &agent, LABEL)
    });
    let token = token.inspect_err(|error| {
        if !matches!(error, Error::Internal(_)) {
            app.usage().failed_login(None, client, false);
        }
    })?;
    app.code_throttle().forgive(&network);
    Ok(token)
}

fn refused() -> Error {
    Error::Forbidden(
        "this code does not work: it is wrong, was used, or is more than 10 minutes old".into(),
    )
}
