//! From a credential to an actor.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};

use super::access::Actor;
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
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| Error::internal(anyhow::anyhow!("no randomness: {error}")))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub(super) fn hash_secret(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

/// Who a credential belongs to, right now, unless they are suspended. Long-lived connections ask again
/// as they go.
pub fn authenticate(app: &App, credential: &Credential) -> Result<Actor> {
    app.read(|connection| {
        match credential {
            Credential::Token(token) => {
                let actor = connection
                .prepare_cached(
                    "SELECT t.agent_id FROM agent_tokens t JOIN agents a ON a.id = t.agent_id
                     WHERE t.token_hash = ?1 AND t.revoked_at IS NULL AND a.deactivated_at IS NULL",
                )?
                .query_row([hash_secret(token)], |row| row.get(0))
                .optional()?
                .map(|id| Actor::Agent { id })
                .ok_or(Error::Unauthenticated)?;
                suspensions::refuse_actor(connection, &actor)?;
                Ok(actor)
            }
            Credential::Session(secret) => {
                let (id, opened_at): (String, Timestamp) = connection
                .prepare_cached(
                    "SELECT user_id, created_at FROM sessions WHERE token_hash = ?1 AND expires_at > ?2",
                )?
                .query_row((hash_secret(secret), Timestamp::now()), |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?
                .ok_or(Error::Unauthenticated)?;
                suspensions::check_session(connection, &id, opened_at)?;
                Ok(Actor::User { id })
            }
        }
    })
}

/// Checks a username and password and opens a session. `client` is the address it came from,
/// which failed attempts are counted against. Returns the secret for the session cookie.
pub fn log_in(app: &App, username: &str, password: &str, client: &str) -> Result<String> {
    let username = username.trim().to_lowercase();
    // Counted before the slow check, so parallel guesses cannot slip past the limit.
    app.login_throttle().attempt(&username, client)?;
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
