//! The domain, independent of HTTP. Every public function takes the acting `Actor` and checks its
//! permission itself, so no surface can forget to.

pub mod access;
pub mod agents;
pub mod analytics;
pub mod attachments;
pub mod audit;
pub mod auth;
pub mod board;
pub mod canvas;
pub mod codes;
pub mod connect;
pub mod database;
mod directory;
pub mod events;
pub mod members;
pub mod overview;
pub mod projects;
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

/// How SQLite would run a query on a workspace's file, for the tests of what must stay fast in a large one. What
/// its parameters are given changes nothing.
#[cfg(test)]
fn plan(sql: &str, params: impl Params) -> String {
    plan_with(&crate::db::WORKSPACE, sql, params)
}

/// The same for a query with more parameters than are worth giving.
#[cfg(test)]
fn plan_of(sql: &str) -> String {
    plan_in(&crate::db::WORKSPACE, sql, |statement| {
        Ok(statement.raw_query())
    })
}

#[cfg(test)]
fn plan_with(schema: &crate::db::Schema, sql: &str, params: impl Params) -> String {
    plan_in(schema, sql, |statement| statement.query(params))
}

#[cfg(test)]
fn plan_in(
    schema: &crate::db::Schema,
    sql: &str,
    ask: impl for<'s> FnOnce(&'s mut rusqlite::Statement<'_>) -> rusqlite::Result<rusqlite::Rows<'s>>,
) -> String {
    let mut connection = Connection::open_in_memory().unwrap();
    schema.apply(&mut connection, None).unwrap();
    let mut statement = connection
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    let steps = ask(&mut statement).unwrap().mapped(|row| row.get(3));
    steps
        .collect::<rusqlite::Result<Vec<String>>>()
        .unwrap()
        .join("\n")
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

/// A text of several lines as it is kept: without the codes that a terminal's output brings along, which
/// colour it there and are only noise anywhere else, nor any other control character but tabs and breaks.
pub fn clean_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '\u{1b}' => match rest.peek() {
                // Colours and moves: up to a letter.
                Some('[') => {
                    rest.next();
                    while rest.next_if(|c| matches!(c, ' '..='?')).is_some() {}
                    rest.next_if(|c| matches!(c, '@'..='~'));
                }
                // Titles and links: up to a bell, or an escape and a backslash. Never past the line, so that
                // one without an end takes nothing else with it.
                Some(']') => {
                    while rest
                        .next_if(|c| !matches!(c, '\u{7}' | '\u{1b}' | '\n' | '\r'))
                        .is_some()
                    {}
                }
                Some('(' | ')') => {
                    rest.next();
                    rest.next_if(char::is_ascii_alphanumeric);
                }
                Some('\\') => _ = rest.next(),
                _ => {}
            },
            '\n' | '\r' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::clean_text;

    #[test]
    fn what_a_terminal_adds_is_left_out() {
        for (pasted, kept) in [
            (
                "\x1b[1m\x1b[32m✓\x1b[0m ok \x1b[38;2;255;0;0mred\x1b[m",
                "✓ ok red",
            ),
            (
                "\x1b]8;;https://a.example\x1b\\link\x1b]8;;\x1b\\ on",
                "link on",
            ),
            ("\x1b]0;title\x07$ ls\x1b[K\x1b(B", "$ ls"),
            ("10%\r20%\n\ta\x07b\x08c\0", "10%\r20%\n\tabc"),
            // Without an end, nothing after it is lost.
            ("a\x1b]0;title\nb\x1b[31", "a\nb"),
            ("a\x1b", "a"),
            (
                "[32m is text, and so is 日本 👩‍💻",
                "[32m is text, and so is 日本 👩‍💻",
            ),
        ] {
            assert_eq!(clean_text(pasted), kept, "{pasted:?}");
        }
    }
}
