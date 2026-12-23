//! People. Created, and their passwords reset, by an instance admin or the operator.

use argon2::Argon2;
use argon2::password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash};
use rusqlite::{Connection, OptionalExtension, Row};
use serde::Serialize;
use serde_json::json;

use super::access::{Actor, require_instance_admin};
use super::events::{NewEvent, append_of_account};
use super::{check_handle, check_text, new_id, suspensions, workspaces};
use crate::db::PlatformTx;
use crate::time::Timestamp;
use crate::{App, Error, Result};

#[derive(Debug, Clone, Serialize)]
pub struct User {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub is_admin: bool,
    pub created_at: Timestamp,
}

pub struct NewUser {
    pub username: String,
    /// Defaults to the username.
    pub display_name: Option<String>,
    pub password: String,
    pub is_admin: bool,
}

const COLUMNS: &str = "id, username, display_name, is_admin, created_at";

fn from_row(row: &Row) -> rusqlite::Result<User> {
    Ok(User {
        id: row.get(0)?,
        username: row.get(1)?,
        display_name: row.get(2)?,
        is_admin: row.get(3)?,
        created_at: row.get(4)?,
    })
}

pub(super) fn find_by_username(connection: &Connection, username: &str) -> Result<Option<User>> {
    let sql = format!("SELECT {COLUMNS} FROM users WHERE username = ?1");
    Ok(connection
        .query_row(&sql, [username], from_row)
        .optional()?)
}

/// The user behind an actor: themselves, or None for an agent or the operator.
pub fn current(app: &App, actor: &Actor) -> Result<Option<User>> {
    let Actor::User { id } = actor else {
        return Ok(None);
    };
    app.platform_read(|connection| {
        let sql = format!("SELECT {COLUMNS} FROM users WHERE id = ?1");
        Ok(connection.query_row(&sql, [id], from_row).optional()?)
    })
}

/// Finds a user by name, for the operator's commands that act as somebody.
pub fn by_username(app: &App, actor: &Actor, username: &str) -> Result<User> {
    app.platform_read(|connection| {
        require_instance_admin(connection, actor)?;
        find_by_username(connection, username)?.ok_or(Error::NotFound("user"))
    })
}

/// Creates a user who belongs to no workspace yet.
pub fn create(app: &App, actor: &Actor, new: NewUser) -> Result<User> {
    let hash = hash_password(&new.password)?;
    app.platform_write(|tx| {
        require_instance_admin(tx, actor)?;
        insert(tx, actor, &new, &hash)
    })
}

/// Creates the very first user, an instance admin. Refused once any user exists.
pub fn create_first_admin(app: &App, actor: &Actor, new: NewUser) -> Result<User> {
    let hash = hash_password(&new.password)?;
    app.platform_write(|tx| {
        require_instance_admin(tx, actor)?;
        let started: bool =
            tx.query_row("SELECT EXISTS (SELECT 1 FROM users)", [], |row| row.get(0))?;
        if started {
            return Err(Error::Conflict("this instance already has users".into()));
        }
        let new = NewUser {
            is_admin: true,
            ..new
        };
        insert(tx, actor, &new, &hash)
    })
}

/// Whether an account may take this name. The one place to ask, for every way there is or will be of
/// creating an account or renaming one. A banned name is refused as any taken one is.
pub(super) fn check_username(connection: &Connection, username: &str) -> Result<()> {
    check_handle("username", username)?;
    if suspensions::is_banned_username(connection, username)? {
        return Err(Error::Conflict(TAKEN.into()));
    }
    Ok(())
}

const TAKEN: &str = "this username is taken";

fn insert(tx: &PlatformTx, actor: &Actor, new: &NewUser, hash: &str) -> Result<User> {
    check_username(tx, &new.username)?;
    let display_name = new.display_name.as_ref().unwrap_or(&new.username);
    let user = User {
        id: new_id(),
        username: new.username.clone(),
        display_name: check_text("display_name", display_name, 80)?,
        is_admin: new.is_admin,
        created_at: Timestamp::now(),
    };
    tx.execute(
        "INSERT INTO users (id, username, display_name, is_admin, created_at, password_hash)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (
            &user.id,
            &user.username,
            &user.display_name,
            user.is_admin,
            user.created_at,
            hash,
        ),
    )
    .map_err(|error| Error::on_duplicate(error, TAKEN))?;
    let event = NewEvent {
        verb: "created",
        subject_type: "user",
        subject_id: &user.id,
        payload: json!({ "username": user.username, "is_admin": user.is_admin }),
    };
    append_of_account(tx, actor, event)?;
    Ok(user)
}

/// Sets a new password and signs the user out everywhere.
pub fn reset_password(app: &App, actor: &Actor, username: &str, password: &str) -> Result<()> {
    let hash = hash_password(password)?;
    app.platform_write(|tx| {
        require_instance_admin(tx, actor)?;
        let user = find_by_username(tx, username)?.ok_or(Error::NotFound("user"))?;
        tx.execute(
            "UPDATE users SET password_hash = ?1 WHERE id = ?2",
            (&hash, &user.id),
        )?;
        for workspace in workspaces::of_user(tx, &user.id)? {
            tx.touch(&workspace);
        }
        tx.execute("DELETE FROM sessions WHERE user_id = ?1", [&user.id])?;
        tx.execute("DELETE FROM login_devices WHERE user_id = ?1", [&user.id])?;
        let event = NewEvent {
            verb: "password_reset",
            subject_type: "user",
            subject_id: &user.id,
            payload: json!({ "username": user.username }),
        };
        append_of_account(tx, actor, event)?;
        Ok(())
    })
}

/// Argon2id with the crate's defaults (19 MiB, 2 passes), which are OWASP's.
fn hash_password(password: &str) -> Result<String> {
    if !(10..=1024).contains(&password.len()) {
        return Err(Error::invalid(
            "password",
            "must be 10 to 1024 characters long",
        ));
    }
    let hash = Argon2::default()
        .hash_password(password.as_bytes())
        .map_err(|error| Error::internal(anyhow::anyhow!("argon2: {error}")))?;
    Ok(hash.to_string())
}

/// Checks a password. Without a hash (no such user) it takes as long and answers false.
pub(super) fn verify_password(password: &str, hash: Option<&str>) -> bool {
    // A hash of a random password nobody has, with the same parameters as `hash_password`.
    const DECOY: &str = "$argon2id$v=19$m=19456,t=2,p=1$ZmVlZG1lLWRlY295LXNhbHQ$\
                         AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let Ok(parsed) = PasswordHash::new(hash.unwrap_or(DECOY)) else {
        return false;
    };
    let matches = Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok();
    matches && hash.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords() {
        let hash = hash_password("correct horse").unwrap();
        assert!(hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
        assert!(verify_password("correct horse", Some(&hash)));
        assert!(!verify_password("wrong horse", Some(&hash)));
        assert!(!verify_password("correct horse", None));
        assert!(hash_password("short").is_err());
    }
}
