//! The domain, independent of HTTP. Every public function takes the acting `Actor` and checks its
//! permission itself, so no surface can forget to.

pub mod access;
pub mod agents;
pub mod attachments;
pub mod audit;
pub mod auth;
pub mod board;
pub mod codes;
pub mod connect;
mod directory;
pub mod events;
pub mod members;
pub mod reports;
pub mod search;
pub mod suspensions;
pub mod tasks;
pub mod throttle;
pub mod tokens;
pub mod upkeep;
pub mod usage;
pub mod users;
pub mod wiki;
pub mod workspaces;

use std::collections::BTreeSet;

use rusqlite::{Connection, Params, Row};

use crate::{Error, Result};
pub use access::{Access, Actor, Role};

/// A new UUIDv7: unique, and sorted by creation time.
pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// Runs a query and collects its rows.
pub fn query_all<T>(
    connection: &Connection,
    sql: &str,
    params: impl Params,
    map: impl FnMut(&Row) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let mut statement = connection.prepare_cached(sql)?;
    let rows = statement.query_map(params, map)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// How SQLite would run a query on a workspace's file, for the tests of what must stay fast in a large one.
#[cfg(test)]
fn plan(sql: &str, params: impl Params) -> String {
    plan_with(&crate::db::WORKSPACE, sql, params)
}

#[cfg(test)]
fn plan_with(schema: &crate::db::Schema, sql: &str, params: impl Params) -> String {
    let mut connection = Connection::open_in_memory().unwrap();
    schema.apply(&mut connection, None).unwrap();
    let sql = format!("EXPLAIN QUERY PLAN {sql}");
    let steps: Vec<String> = query_all(&connection, &sql, params, |row| row.get(3)).unwrap();
    steps.join("\n")
}

/// A name used in URLs and mentions: lowercase ASCII letters, digits, `-` and `_`. At most 32
/// characters, so it can never be mistaken for an id.
pub fn check_handle(field: &'static str, value: &str) -> Result<()> {
    let first_ok = value.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit());
    let all_ok = value
        .bytes()
        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'));
    if first_ok && all_ok && value.len() <= 32 {
        return Ok(());
    }
    Err(Error::invalid(
        field,
        "use 1 to 32 lowercase letters, digits, '-' or '_', starting with a letter or digit",
    ))
}

/// Trims a one-line text meant for people and checks its length.
pub fn check_text(field: &'static str, value: &str, max: usize) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(Error::invalid(
            field,
            format!("must be a single line of 1 to {max} characters"),
        ));
    }
    Ok(value.to_owned())
}

const MAX_LABELS: usize = 20;

/// Trimmed, lowercase, sorted and without repetition.
pub fn check_labels(labels: &[String]) -> Result<Vec<String>> {
    let labels = labels
        .iter()
        .map(|label| check_text("labels", &label.to_lowercase(), 32))
        .collect::<Result<BTreeSet<_>>>()?;
    if labels.len() > MAX_LABELS {
        let message = format!("use at most {MAX_LABELS} labels");
        return Err(Error::invalid("labels", message));
    }
    Ok(labels.into_iter().collect())
}
