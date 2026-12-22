//! From a credential to an actor.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::OptionalExtension;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::access::{Access, Actor, Role};
use super::events::NewEvent;
use super::{suspensions, users};
use crate::time::Timestamp;
use crate::{App, Error, Result};

pub const SESSION_DAYS: i64 = 30;

/// What a request proves its identity with.
#[derive(Clone)]
pub enum Credential {
    /// An agent's bearer token.
    Token(String),
    /// A browser's session cookie.
    Session(String),
}

/// 256 random bits, as 43 URL-safe characters.
pub fn new_secret() -> Result<String> {
    random_text::<32>()
}

/// So many random bytes, as URL-safe characters.
pub(super) fn random_text<const BYTES: usize>() -> Result<String> {
    let mut bytes = [0u8; BYTES];
    getrandom::fill(&mut bytes)
        .map_err(|error| Error::internal(anyhow::anyhow!("no randomness: {error}")))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub(super) fn hash_secret(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

/// How long the time of a token's last use may be out of date: a busy agent need not write it on
/// every call.
const USE_KEPT_FOR: i64 = 60;

/// Who a credential belongs to, right now, unless they are suspended. Long-lived connections ask again
/// as they go; a request comes in through `admit`.
pub fn authenticate(app: &App, credential: &Credential) -> Result<Actor> {
    let identified = identify(app, credential)?;
    keep_use(app, &identified);
    Ok(identified.actor)
}

/// `authenticate` for a new request, which is counted, and refused if whoever sends it sends far too
/// many (`usage`). `client` is the address it came from: only a credential that is not accepted counts
/// against it.
pub fn admit(app: &App, credential: &Credential, client: &str) -> Result<Actor> {
    match identify(app, credential) {
        Ok(identified) => {
            app.usage()
                .request(&identified.actor, identified.workspace_id.as_deref())?;
            keep_use(app, &identified);
            Ok(identified.actor)
        }
        Err(error @ (Error::Unauthenticated | Error::Suspended(_))) => {
            app.usage().refused(client)?;
            Err(error)
        }
        Err(error) => Err(error),
    }
}

/// `admit` for a request that came with no credential where it takes one.
pub fn refuse_without_credential(app: &App, client: &str) -> Error {
    refuse(app, client, Error::NoToken)
}

/// Counts what `client` sent in place of a credential as a refused one, and answers it with `error`, or
/// with a wait if it sends too many.
pub(crate) fn refuse(app: &App, client: &str, error: Error) -> Error {
    match app.usage().refused(client) {
        Ok(()) => error,
        Err(wait) => wait,
    }
}

struct Identified {
    actor: Actor,
    /// An agent's.
    workspace_id: Option<String>,
    /// The token whose last use is out of date.
    stale: Option<String>,
}

/// Only reads: what a call that gets in leaves behind is `keep_use`.
fn identify(app: &App, credential: &Credential) -> Result<Identified> {
    app.read(|connection| match credential {
        Credential::Token(token) => {
            let (agent, token, workspace_id, last_used): (
                String,
                String,
                String,
                Option<Timestamp>,
            ) = connection
                .prepare_cached(
                    "SELECT t.agent_id, t.id, a.workspace_id, t.last_used_at
                     FROM agent_tokens t JOIN agents a ON a.id = t.agent_id
                     WHERE t.token_hash = ?1 AND t.revoked_at IS NULL AND a.deactivated_at IS NULL",
                )?
                .query_row([hash_secret(token)], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })
                .optional()?
                .ok_or(Error::Unauthenticated)?;
            let actor = Actor::agent(agent);
            suspensions::refuse_actor(connection, &actor)?;
            let stale = last_used
                .is_none_or(|at| at.plus_seconds(USE_KEPT_FOR) <= Timestamp::now())
                .then_some(token);
            Ok(Identified {
                actor,
                workspace_id: Some(workspace_id),
                stale,
            })
        }
        Credential::Session(secret) => {
            let (id, opened_at): (String, Timestamp) = connection
                .prepare_cached(
                    "SELECT user_id, created_at FROM sessions WHERE token_hash = ?1 AND expires_at > ?2",
                )?
                .query_row((hash_secret(secret), Timestamp::now()), |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .optional()?
                .ok_or(Error::Unauthenticated)?;
            suspensions::check_session(connection, &id, opened_at)?;
            Ok(Identified {
                actor: Actor::user(id),
                workspace_id: None,
                stale: None,
            })
        }
    })
}

/// Records the use of a token that is out of date, if this is one.
fn keep_use(app: &App, identified: &Identified) {
    if let Some(token) = &identified.stale
        && let Err(error) = record_use(app, &identified.actor, token)
    {
        // Not a reason to refuse the call. The next one tries again.
        tracing::warn!("cannot record the use of a token: {error}");
    }
}

/// Keeps when a token was used. The first time is an event: its agent has connected.
fn record_use(app: &App, agent: &Actor, token: &str) -> Result<()> {
    app.write(|tx| {
        let now = Timestamp::now();
        let first = tx.execute(
            "UPDATE agent_tokens SET last_used_at = ?1 WHERE id = ?2 AND last_used_at IS NULL",
            (now, token),
        )? == 1;
        if !first {
            tx.execute(
                "UPDATE agent_tokens SET last_used_at = ?1 WHERE id = ?2",
                (now, token),
            )?;
            return Ok(());
        }
        let (slug, id, name, label): (String, String, String, String) = tx.query_row(
            "SELECT w.slug, a.id, a.name, t.label
             FROM agent_tokens t JOIN agents a ON a.id = t.agent_id
             JOIN workspaces w ON w.id = a.workspace_id WHERE t.id = ?1",
            [token],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        let access = Access::require(tx, agent, &slug, Role::Viewer)?;
        tx.record(
            &access,
            NewEvent {
                verb: "connected",
                subject_type: "agent",
                subject_id: &id,
                payload: json!({ "name": name, "label": label }),
            },
        )?;
        Ok(())
    })
}

/// Checks a username and password and opens a session. `client` is the address it came from,
/// which failed attempts are counted against. Returns the secret for the session cookie.
pub fn log_in(app: &App, username: &str, password: &str, client: &str) -> Result<String> {
    let username = username.trim().to_lowercase();
    // Counted before the slow check, so parallel guesses cannot slip past the limit.
    app.login_throttle()
        .attempt(&username, client)
        .inspect_err(|_| app.usage().failed_login(None, client, true))?;
    let found: Option<(String, String)> = app.read(|connection| {
        Ok(connection
            .query_row(
                "SELECT id, password_hash FROM users WHERE username = ?1",
                [&username],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    })?;
    let hash = found.as_ref().map(|(_, hash)| hash.as_str());
    if !users::verify_password(password, hash) {
        let user = found.as_ref().map(|(id, _)| id.as_str());
        app.usage().failed_login(user, client, false);
        return Err(Error::Unauthenticated);
    }
    let (user_id, checked_hash) = found.ok_or(Error::Unauthenticated)?;
    app.login_throttle().succeeded(&username, client);

    let secret = new_secret()?;
    let now = Timestamp::now();
    app.write(|tx| {
        // Only who has the password is told of a suspension.
        suspensions::refuse_actor(tx, &Actor::user(&user_id))?;
        tx.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])?;
        // The hash again: a password reset during the check above must win.
        let opened = tx.execute(
            "INSERT INTO sessions (token_hash, user_id, created_at, expires_at)
             SELECT ?1, id, ?3, ?4 FROM users WHERE id = ?2 AND password_hash = ?5",
            (
                hash_secret(&secret),
                &user_id,
                now,
                now.plus_seconds(SESSION_DAYS * 24 * 60 * 60),
                &checked_hash,
            ),
        )?;
        if opened == 0 {
            return Err(Error::Unauthenticated);
        }
        Ok(())
    })?;
    Ok(secret)
}

/// Asks a logged-in person for their password again, before something that a session left open on a
/// shared screen must not be enough for. Wrong ones count as failed logins do.
pub fn confirm_password(app: &App, actor: &Actor, password: &str, client: &str) -> Result<()> {
    let (username, hash): (String, String) = app.read(|connection| {
        connection
            .query_row(
                "SELECT username, password_hash FROM users WHERE id = ?1",
                [actor.id()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(Error::Unauthenticated)
    })?;
    app.login_throttle().attempt(&username, client)?;
    if !users::verify_password(password, Some(&hash)) {
        app.usage().failed_login(actor.id(), client, false);
        return Err(Error::invalid("password", "is not your password"));
    }
    app.login_throttle().succeeded(&username, client);
    Ok(())
}

pub fn log_out(app: &App, session: &str) -> Result<()> {
    app.write(|tx| {
        tx.execute(
            "DELETE FROM sessions WHERE token_hash = ?1",
            [hash_secret(session)],
        )?;
        Ok(())
    })
}
