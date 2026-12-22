//! From a credential to an actor.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};

use super::access::Actor;
use super::users;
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

/// Who a credential belongs to, right now. Long-lived connections ask again as they go.
pub fn authenticate(app: &App, credential: &Credential) -> Result<Actor> {
    app.read(|connection| {
        let actor = match credential {
            Credential::Token(token) => connection
                .prepare_cached(
                    "SELECT t.agent_id FROM agent_tokens t JOIN agents a ON a.id = t.agent_id
                     WHERE t.token_hash = ?1 AND t.revoked_at IS NULL AND a.deactivated_at IS NULL",
                )?
                .query_row([hash_secret(token)], |row| row.get(0))
                .optional()?
                .map(|id| Actor::Agent { id }),
            Credential::Session(secret) => connection
                .prepare_cached(
                    "SELECT user_id FROM sessions WHERE token_hash = ?1 AND expires_at > ?2",
                )?
                .query_row((hash_secret(secret), Timestamp::now()), |row| row.get(0))
                .optional()?
                .map(|id| Actor::User { id }),
        };
        actor.ok_or(Error::Unauthenticated)
    })
}

/// The browsers that are remembered for each person. The one used longest ago goes first.
const DEVICES: i64 = 10;

/// The secrets for a browser's cookies.
pub struct LoggedIn {
    pub session: String,
    /// Says later that somebody logged in to this account here before. It opens nothing by itself.
    pub device: String,
}

/// `log_in_from` a browser that was never here before. Returns the secret for the session cookie.
pub fn log_in(app: &App, username: &str, password: &str, client: &str) -> Result<String> {
    log_in_from(app, username, password, client, None).map(|secrets| secrets.session)
}

/// Checks a username and password and opens a session. `client` is the address it came from, which
/// failed attempts are counted against. A browser with a `device` of the account is counted by that
/// instead, so that nothing that strangers do keeps the person out of the ones they use.
pub fn log_in_from(
    app: &App,
    username: &str,
    password: &str,
    client: &str,
    device: Option<&str>,
) -> Result<LoggedIn> {
    let username = username.trim().to_lowercase();
    let known = match device {
        None => None,
        Some(device) => app.read(|connection| {
            let known = connection.query_row(
                "SELECT EXISTS (SELECT 1 FROM login_devices d JOIN users u ON u.id = d.user_id
                     WHERE d.token_hash = ?1 AND u.username = ?2)",
                (hash_secret(device), &username),
                |row| row.get::<_, bool>(0),
            )?;
            Ok(known.then(|| device.to_owned()))
        })?,
    };
    // Counted before the slow check, so parallel guesses cannot slip past the limit.
    let counted_as = match &known {
        Some(device) => format!("device {}", URL_SAFE_NO_PAD.encode(hash_secret(device))),
        None => client.to_owned(),
    };
    app.login_throttle().attempt(&username, &counted_as)?;
    if known.is_none() {
        app.login_throttle().attempt_as_stranger(&username)?;
    }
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
    app.login_throttle().succeeded(&username, &counted_as);
    if known.is_none() {
        app.login_throttle().succeeded_as_stranger(&username);
    }

    let secret = new_secret()?;
    let device = known.map_or_else(new_secret, Ok)?;
    let now = Timestamp::now();
    app.write(|tx| {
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
        tx.execute(
            "INSERT INTO login_devices (token_hash, user_id, last_used_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (token_hash) DO UPDATE SET last_used_at = excluded.last_used_at",
            (hash_secret(&device), &user_id, now),
        )?;
        tx.execute(
            "DELETE FROM login_devices WHERE user_id = ?1 AND token_hash NOT IN
                 (SELECT token_hash FROM login_devices WHERE user_id = ?1
                  ORDER BY last_used_at DESC LIMIT ?2)",
            (&user_id, DEVICES),
        )?;
        Ok(())
    })?;
    Ok(LoggedIn {
        session: secret,
        device,
    })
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
