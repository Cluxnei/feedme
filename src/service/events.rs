//! The append-only event log: what the activity feed, live updates and history are made of.

use rusqlite::{OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::access::{Access, Actor, Role};
use super::query_all;
use crate::db::WriteTx;
use crate::page::{Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Error, Result};

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub id: i64,
    pub actor: EventActor,
    /// Past tense: `created`, `moved`.
    pub verb: String,
    pub subject: Subject,
    /// What a reader needs to understand the event without looking the subject up.
    pub payload: Value,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, Serialize)]
pub struct EventActor {
    pub kind: String,
    pub id: Option<String>,
    /// The current name: a user's display name, an agent's name, or `system`.
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Subject {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
}

pub struct NewEvent<'a> {
    pub verb: &'a str,
    pub subject_type: &'a str,
    pub subject_id: &'a str,
    pub payload: Value,
}

impl WriteTx<'_> {
    /// Records what this transaction does to the workspace. Call it in every service function that
    /// changes something: the event commits, or rolls back, with the change.
    pub fn record(&self, access: &Access, event: NewEvent) -> Result<i64> {
        let id = append(self, &access.actor, Some(&access.workspace.id), event)?;
        let change = (access.actor.clone(), access.workspace.id.clone());
        self.changes.borrow_mut().push(change);
        Ok(id)
    }
}

/// `record` for the rare change made without an `Access`: a workspace's own creation, and
/// instance-level events, whose `workspace_id` is None and which no workspace can read.
pub(super) fn append(
    tx: &WriteTx,
    actor: &Actor,
    workspace_id: Option<&str>,
    event: NewEvent,
) -> Result<i64> {
    tx.execute(
        "INSERT INTO events
             (workspace_id, actor_kind, actor_id, verb, subject_type, subject_id, payload, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        (
            workspace_id,
            actor.kind(),
            actor.id(),
            event.verb,
            event.subject_type,
            event.subject_id,
            event.payload.to_string(),
            Timestamp::now(),
        ),
    )?;
    if let Some(workspace_id) = workspace_id {
        tx.touched.borrow_mut().push(workspace_id.to_owned());
    }
    Ok(tx.last_insert_rowid())
}

const SELECT: &str = "
    SELECT e.id, e.actor_kind, e.actor_id,
           coalesce(u.display_name, a.name, 'system') AS actor_name,
           e.verb, e.subject_type, e.subject_id, e.payload, e.created_at
    FROM events e
    LEFT JOIN users u ON e.actor_kind = 'user' AND u.id = e.actor_id
    LEFT JOIN agents a ON e.actor_kind = 'agent' AND a.id = e.actor_id";

fn from_row(row: &Row) -> rusqlite::Result<Event> {
    let payload: String = row.get(7)?;
    Ok(Event {
        id: row.get(0)?,
        actor: EventActor {
            kind: row.get(1)?,
            id: row.get(2)?,
            name: row.get(3)?,
        },
        verb: row.get(4)?,
        subject: Subject {
            kind: row.get(5)?,
            id: row.get(6)?,
        },
        payload: serde_json::from_str(&payload).unwrap_or_default(),
        created_at: row.get(8)?,
    })
}

/// Narrows a listing. A subject id needs no type: ids are unique across types.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Filter {
    pub actor: Option<String>,
    pub subject_type: Option<String>,
    pub subject_id: Option<String>,
}

/// The query of `list`. Only with the conditions that are asked for: SQLite takes no index for one that
/// may turn out not to be, and would read the whole log of the workspace.
fn narrowed(filter: &Filter, after: bool) -> String {
    let conditions = [
        (after, " AND e.id < ?2"),
        (filter.actor.is_some(), " AND e.actor_id = ?3"),
        (filter.subject_type.is_some(), " AND e.subject_type = ?4"),
        (filter.subject_id.is_some(), " AND e.subject_id = ?5"),
        // Told in the history of the card that is cited. Here, the text that cites it is told already.
        (filter.subject_id.is_none(), " AND e.verb <> 'mentioned'"),
    ];
    let asked: String = conditions
        .into_iter()
        .filter_map(|(asked, condition)| asked.then_some(condition))
        .collect();
    format!("{SELECT} WHERE e.workspace_id = ?1{asked} ORDER BY e.id DESC LIMIT ?6")
}

/// Newest first.
pub fn list(
    app: &App,
    actor: &Actor,
    slug: &str,
    filter: &Filter,
    page: &PageRequest,
) -> Result<Page<Event>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let after = page.after::<i64>()?;
        let rows = query_all(
            connection,
            &narrowed(filter, after.is_some()),
            (
                &access.workspace.id,
                after,
                &filter.actor,
                &filter.subject_type,
                &filter.subject_id,
                page.fetch(),
            ),
            from_row,
        )?;
        Ok(Page::build(rows, page, |event| event.id))
    })
}

/// How far apart files may be attached and still be one line.
const APART: i64 = 60 * 60 * 1000;
/// The most events that one page of `list_joined` goes through.
const JOINED_MOST: i64 = 2000;
/// How many names of files a line keeps.
const JOINED_NAMES: usize = 3;

/// `list` for who reads it as a feed: the files that someone attached one after the other to the same thing
/// are one event, however many. Its `payload` has `count` and the first `files` by name instead of `file`; its
/// time is the last one's, and its id the first one's, which stays the same while more arrive.
pub fn list_joined(
    app: &App,
    actor: &Actor,
    slug: &str,
    filter: &Filter,
    page: &PageRequest,
) -> Result<Page<Event>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let after = page.after::<i64>()?;
        let mut statement = connection.prepare_cached(&narrowed(filter, after.is_some()))?;
        let mut rows = statement.query((
            &access.workspace.id,
            after,
            &filter.actor,
            &filter.subject_type,
            &filter.subject_id,
            JOINED_MOST + 1,
        ))?;
        let (mut items, mut read, mut more) = (Vec::<Event>::new(), 0, false);
        // When the oldest file of the last line was attached.
        let mut before = Timestamp(0);
        while let Some(row) = rows.next()? {
            let event = from_row(row)?;
            read += 1;
            let at = event.created_at;
            let joins = items
                .last()
                .is_some_and(|last| follows(last, &event) && before.0 - at.0 <= APART);
            if read > JOINED_MOST || (!joins && items.len() == page.limit()) {
                more = true;
                break;
            }
            before = at;
            match items.last_mut().filter(|_| joins) {
                Some(last) => join(last, event),
                None => items.push(event),
            }
        }
        let next_cursor = items
            .last()
            .filter(|_| more)
            .map(|last| crate::page::cursor(&last.id));
        Ok(Page { items, next_cursor })
    })
}

/// Whether both tell of a file attached by the same one to the same thing.
fn follows(last: &Event, event: &Event) -> bool {
    last.verb == "file_attached"
        && event.verb == last.verb
        && event.subject.id == last.subject.id
        && event.subject.kind == last.subject.kind
        && event.actor.id == last.actor.id
        && event.actor.kind == last.actor.kind
}

fn join(last: &mut Event, event: Event) {
    last.id = event.id;
    let Value::Object(payload) = &mut last.payload else {
        return;
    };
    let file = &event.payload["file"];
    if let Some(first) = payload.remove("file") {
        payload.remove("attachment_id");
        payload.insert("files".into(), Value::Array(vec![first]));
        payload.insert("count".into(), 1.into());
    }
    let count = payload["count"].as_u64().unwrap_or(1) + 1;
    payload.insert("count".into(), count.into());
    if let Some(Value::Array(files)) = payload.get_mut("files")
        && files.len() < JOINED_NAMES
    {
        files.push(file.clone());
    }
}

/// Who a listing by `actor` is about. None for an id that says nothing in this workspace: neither its
/// agent, nor one of its people, nor someone who did something in it.
pub fn find_actor(app: &App, actor: &Actor, slug: &str, id: &str) -> Result<Option<EventActor>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let sought = (&access.workspace.id, id);
        let name = |sql: &str| {
            let row = connection.query_row(sql, sought, |row| row.get::<_, String>(0));
            row.optional()
        };
        let found = |kind: &str, name| EventActor {
            kind: kind.into(),
            id: Some(id.to_owned()),
            name,
        };
        if let Some(name) = name("SELECT name FROM agents WHERE workspace_id = ?1 AND id = ?2")? {
            return Ok(Some(found("agent", name)));
        }
        let user = name(
            "SELECT display_name FROM users WHERE id = ?2 AND (
                 EXISTS (SELECT 1 FROM memberships WHERE workspace_id = ?1 AND user_id = ?2)
                 OR EXISTS (SELECT 1 FROM events WHERE workspace_id = ?1 AND actor_id = ?2))",
        )?;
        Ok(user.map(|name| found("user", name)))
    })
}

/// Oldest first, from just after `after`: how a stream catches up.
pub fn since(app: &App, actor: &Actor, slug: &str, after: i64, limit: usize) -> Result<Vec<Event>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        query_all(
            connection,
            &format!("{SELECT} WHERE e.workspace_id = ?1 AND e.id > ?2 ORDER BY e.id LIMIT ?3"),
            (&access.workspace.id, after, limit as i64),
            from_row,
        )
    })
}

/// The id of the workspace's newest event, 0 if none. A page rendered after reading it can open
/// its stream from there without a gap.
pub fn latest_id(app: &App, actor: &Actor, slug: &str) -> Result<i64> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        connection
            .query_row(
                "SELECT coalesce(max(id), 0) FROM events WHERE workspace_id = ?1",
                [&access.workspace.id],
                |row| row.get(0),
            )
            .map_err(Error::from)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::plan;

    #[test]
    fn a_narrowed_list_reads_only_what_it_is_about() {
        let some = || Some("x".to_owned());
        let plan =
            |filter: &Filter, after| plan(&narrowed(filter, after), ("w", 9, "x", "x", "x", 51));
        let everything = plan(&Filter::default(), true);
        assert!(
            everything.contains("(workspace_id=? AND id<?)"),
            "{everything}"
        );
        let actor = Filter {
            actor: some(),
            ..Filter::default()
        };
        let actor = plan(&actor, false);
        assert!(actor.contains("(workspace_id=? AND actor_id=?)"), "{actor}");
        for subject_type in [None, some()] {
            let subject = Filter {
                subject_id: some(),
                subject_type,
                ..Filter::default()
            };
            let subject = plan(&subject, false);
            assert!(
                subject.contains("(workspace_id=? AND subject_id=?)"),
                "{subject}"
            );
            assert!(!subject.contains("TEMP B-TREE"), "{subject}");
        }
    }
}
