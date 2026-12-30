//! Comments on frames, in markdown: about a point of what a version shows, or about all of it. They are answered, and
//! resolved, by anybody who may change something. One is edited by its author only, and never deleted.

use std::collections::HashMap;

use rusqlite::{Connection, Row};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::frames::{Frame, find, half};
use super::{MOST_REPLIES, Refusal};
use crate::db::WriteTx;
use crate::page::{Page, PageRequest};
use crate::service::access::{Access, Actor, Role};
use crate::service::board::Person;
use crate::service::board::comments::check_body;
use crate::service::board::mentions::{self, Source, Where};
use crate::service::search::Entry;
use crate::service::{new_id, query_all};
use crate::time::Timestamp;
use crate::{App, Error, Result};

/// A comment, or an answer to one.
#[derive(Debug, Clone, Serialize)]
pub struct Comment {
    pub id: String,
    pub author: Person,
    /// Markdown.
    pub body: String,
    /// The version of the frame that it was made on.
    pub version: i64,
    pub created_at: Timestamp,
    pub edited_at: Option<Timestamp>,
}

/// A comment with all that was answered to it.
#[derive(Debug, Clone, Serialize)]
pub struct Thread {
    #[serde(flatten)]
    pub comment: Comment,
    /// Which comment of its frame it is, counted from the first one: the number on its pin. It stays the same, whatever is
    /// resolved.
    pub number: i64,
    /// Where it points at, as fractions of the frame's width and height. Null, both, if it is about all of it.
    pub x: Option<f64>,
    pub y: Option<f64>,
    /// Null while it is open.
    pub resolved_at: Option<Timestamp>,
    pub resolved_by: Option<Person>,
    /// Oldest first.
    pub replies: Vec<Comment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Open,
    Resolved,
}

const SELECT: &str = "
    SELECT fc.id, fc.author_kind, fc.author_id, a.name, fc.body, fc.version, fc.created_at, fc.edited_at,
           fc.reply_to, fc.x, fc.y, fc.resolved_at, fc.resolved_by_kind, fc.resolved_by_id, coalesce(r.name, 'system')
    FROM frame_comments fc JOIN actors a ON a.id = fc.author_id LEFT JOIN actors r ON r.id = fc.resolved_by_id";

fn comment_from_row(row: &Row) -> rusqlite::Result<Comment> {
    Ok(Comment {
        id: row.get(0)?,
        author: Person {
            kind: row.get(1)?,
            id: row.get(2)?,
            name: row.get(3)?,
        },
        body: row.get(4)?,
        version: row.get(5)?,
        created_at: row.get(6)?,
        edited_at: row.get(7)?,
    })
}

fn thread_from_row(row: &Row) -> rusqlite::Result<Thread> {
    let resolved_by = match row.get::<_, Option<String>>(12)? {
        None => None,
        Some(kind) => Some(Person {
            kind,
            id: row.get::<_, Option<String>>(13)?.unwrap_or_default(),
            name: row.get(14)?,
        }),
    };
    Ok(Thread {
        comment: comment_from_row(row)?,
        // `whole` counts it.
        number: 0,
        x: row.get(9)?,
        y: row.get(10)?,
        resolved_at: row.get(11)?,
        resolved_by,
        replies: Vec::new(),
    })
}

/// Which comments a listing shows. Only with the condition that is asked for, or SQLite takes no index for it.
fn listing(state: Option<State>) -> String {
    let state = match state {
        None => "",
        Some(State::Open) => " AND fc.resolved_at IS NULL",
        Some(State::Resolved) => " AND fc.resolved_at IS NOT NULL",
    };
    format!(
        "{SELECT} WHERE fc.frame_id = ?1 AND fc.reply_to IS NULL AND (?2 IS NULL OR fc.id > ?2){state}
         ORDER BY fc.id LIMIT ?3"
    )
}

const REPLIES: &str = " WHERE fc.reply_to IN (SELECT value FROM json_each(?1)) ORDER BY fc.id";

/// The numbers of some comments of a frame, by going over all of its comments once. `MARKS` counts in the same way.
const NUMBERS: &str = "
    SELECT * FROM (SELECT id, row_number() OVER (ORDER BY id) FROM frame_comments
                   WHERE frame_id = ?1 AND reply_to IS NULL)
    WHERE id IN (SELECT value FROM json_each(?2))";

/// With their numbers and replies.
fn whole(connection: &Connection, frame: &Frame, mut threads: Vec<Thread>) -> Result<Vec<Thread>> {
    let ids: Vec<&str> = threads.iter().map(|it| it.comment.id.as_str()).collect();
    if ids.is_empty() {
        return Ok(threads);
    }
    let mut replies: HashMap<String, Vec<Comment>> = HashMap::new();
    let ids = json!(ids).to_string();
    let numbers = query_all(connection, NUMBERS, (&frame.id, &ids), |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?;
    let numbers: HashMap<String, i64> = numbers.into_iter().collect();
    for (of, reply) in query_all(connection, &format!("{SELECT}{REPLIES}"), [ids], |row| {
        Ok((row.get(8)?, comment_from_row(row)?))
    })? {
        replies.entry(of).or_default().push(reply);
    }
    for thread in &mut threads {
        thread.replies = replies.remove(&thread.comment.id).unwrap_or_default();
        thread.number = numbers.get(&thread.comment.id).copied().unwrap_or(0);
    }
    Ok(threads)
}

/// One comment with its answers, by its id or by that of one of them.
pub fn get(app: &App, actor: &Actor, slug: &str, frame: &str, comment: &str) -> Result<Thread> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let frame = find(connection, access, frame)?;
        thread(connection, &frame, comment)
    })
}

/// What there is to show of a comment where its frame is, without its text.
#[derive(Debug, Clone)]
pub struct Mark {
    pub id: String,
    pub frame: String,
    /// As `Thread::number`.
    pub number: i64,
    pub author: Person,
    pub version: i64,
    /// None if it is about all of the frame.
    pub point: Option<(f64, f64)>,
    pub resolved: bool,
}

/// How many `marks` gives. Whoever opens a canvas gets all of them.
const MOST_MARKS: i64 = 1000;

const MARKS: &str = "
    SELECT * FROM (
        SELECT fc.id, fc.frame_id, row_number() OVER (PARTITION BY fc.frame_id ORDER BY fc.id),
               fc.author_kind, fc.author_id, a.name, fc.version, fc.x, fc.y, fc.resolved_at IS NOT NULL AS resolved
        FROM json_each(?1) wanted
        CROSS JOIN frame_comments fc ON fc.frame_id = wanted.value AND fc.reply_to IS NULL
        JOIN actors a ON a.id = fc.author_id
    ) ORDER BY resolved, id DESC LIMIT ?2";

/// The comments on some frames, by their ids, in one query: the open ones first, and of those the latest.
pub fn marks(app: &App, actor: &Actor, slug: &str, frames: &[&str]) -> Result<Vec<Mark>> {
    app.read(actor, slug, Role::Viewer, |connection, _| {
        let params = (json!(frames).to_string(), MOST_MARKS);
        query_all(connection, MARKS, params, |row| {
            Ok(Mark {
                id: row.get(0)?,
                frame: row.get(1)?,
                number: row.get(2)?,
                author: Person {
                    kind: row.get(3)?,
                    id: row.get(4)?,
                    name: row.get(5)?,
                },
                version: row.get(6)?,
                point: row.get::<_, Option<f64>>(7)?.zip(row.get(8)?),
                resolved: row.get(9)?,
            })
        })
    })
}

/// The comment of a frame with that id, or the one that the answer with that id is to.
fn thread(connection: &Connection, frame: &Frame, id: &str) -> Result<Thread> {
    let sql = format!(
        "{SELECT} WHERE fc.frame_id = ?1 AND fc.reply_to IS NULL
             AND fc.id = (SELECT coalesce(reply_to, id) FROM frame_comments WHERE id = ?2)"
    );
    let found = query_all(connection, &sql, (&frame.id, id), thread_from_row)?;
    let found = whole(connection, frame, found)?;
    found.into_iter().next().ok_or(Error::NotFound("comment"))
}

/// Oldest first, all of them or only those in a state.
pub fn list(
    app: &App,
    actor: &Actor,
    slug: &str,
    frame: &str,
    state: Option<State>,
    page: &PageRequest,
) -> Result<Page<Thread>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let frame = find(connection, access, frame)?;
        let rows = query_all(
            connection,
            &listing(state),
            (&frame.id, page.after::<String>()?, page.fetch()),
            thread_from_row,
        )?;
        let page = Page::build(rows, page, |thread| thread.comment.id.clone());
        Ok(Page {
            items: whole(connection, &frame, page.items)?,
            ..page
        })
    })
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewComment {
    pub body: String,
    /// The version that it is about. The current one if None.
    pub version: Option<i64>,
    /// Both or neither, from 0 to 1.
    pub x: Option<f64>,
    pub y: Option<f64>,
    /// The comment that this answers. A point is of the comment, never of an answer.
    pub reply_to: Option<String>,
    /// Of an answer: whether what it answers is resolved with it.
    #[serde(default)]
    pub resolve: bool,
}

/// Adds a comment, or an answer to one, and gives all that was said there.
pub fn create(
    app: &App,
    actor: &Actor,
    slug: &str,
    frame: &str,
    new: NewComment,
) -> Result<Thread> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let author = actor
            .id()
            .ok_or_else(|| Error::Forbidden("a comment has an author".into()))?;
        let frame = find(tx, access, frame)?;
        frame.must_be_active()?;
        let body = check_body(new.body)?;
        let point = match (new.x, new.y) {
            (None, None) => None,
            (Some(x), Some(y)) => Some((check_part("x", x)?, check_part("y", y)?)),
            _ => return Err(half("x", "y")),
        };
        let version = new.version.unwrap_or(frame.version);
        if !(1..=frame.version).contains(&version) {
            return Err(Error::NotFound("version"));
        }
        let answered = match &new.reply_to {
            Some(_) if point.is_some() => {
                return Err(Error::BadRequest(
                    "a reply has no point: it is where the comment is".into(),
                ));
            }
            Some(comment) => Some(thread(tx, &frame, comment)?),
            None if new.resolve => {
                return Err(Error::BadRequest("resolve goes with reply_to".into()));
            }
            None => None,
        };
        if answered
            .as_ref()
            .is_some_and(|thread| thread.replies.len() >= MOST_REPLIES)
        {
            return Err(Refusal::TooManyReplies.into());
        }
        let reply_to = answered.as_ref().map(|thread| thread.comment.id.as_str());
        let id = new_id();
        tx.execute(
            "INSERT INTO frame_comments
                 (id, frame_id, reply_to, version, x, y, author_kind, author_id, body, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            (
                &id,
                &frame.id,
                reply_to,
                version,
                point.map(|(x, _)| x),
                point.map(|(_, y)| y),
                actor.kind(),
                author,
                &body,
                Timestamp::now(),
            ),
        )?;
        written(tx, access, &frame, &id, "", &body)?;
        let mut more = json!({ "comment_id": id, "version": version });
        if let Some(comment) = reply_to {
            more["reply_to_id"] = comment.into();
        }
        frame.record(tx, access, "commented", more)?;
        if let Some(answered) = answered.as_ref().filter(|_| new.resolve) {
            set_resolved(tx, access, &frame, answered, true)?;
        }
        thread(tx, &frame, &id)
    })
}

fn check_part(field: &'static str, part: f64) -> Result<f64> {
    match (0.0..=1.0).contains(&part) {
        true => Ok(part),
        false => Err(Error::invalid(
            field,
            "must be from 0 to 1: a fraction of the frame's width or height",
        )),
    }
}

/// What follows from a comment's text: what finds it, and the cards that it cites.
fn written(
    tx: &WriteTx,
    access: &Access,
    frame: &Frame,
    id: &str,
    before: &str,
    body: &str,
) -> Result<()> {
    let entry = Entry {
        kind: "frame_comment",
        subject_id: id,
        title: "",
        body,
    };
    tx.index(access, entry)?;
    let source = Source {
        kind: "frame_comment",
        id,
        place: Where::Frame(frame),
    };
    mentions::write(tx, access, &source, before, body)
}

/// What to change: the text, by its author, or whether it is resolved, by anybody who may comment. One a call.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommentPatch {
    pub body: Option<String>,
    /// Of an answer: that what it answers is.
    pub resolved: Option<bool>,
}

pub fn update(
    app: &App,
    actor: &Actor,
    slug: &str,
    frame: &str,
    comment: &str,
    patch: CommentPatch,
) -> Result<Thread> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let frame = find(tx, access, frame)?;
        frame.must_be_active()?;
        let found = thread(tx, &frame, comment)?;
        match (patch.body, patch.resolved) {
            (Some(body), None) => edit(tx, access, &frame, &found, comment, body)?,
            (None, Some(resolved)) => set_resolved(tx, access, &frame, &found, resolved)?,
            _ => {
                return Err(Error::BadRequest(
                    "give body or resolved, one of them".into(),
                ));
            }
        }
        thread(tx, &frame, comment)
    })
}

fn edit(
    tx: &WriteTx,
    access: &Access,
    frame: &Frame,
    thread: &Thread,
    id: &str,
    body: String,
) -> Result<()> {
    let mut all = std::iter::once(&thread.comment).chain(&thread.replies);
    let comment = all.find(|comment| comment.id == id);
    let comment = comment.ok_or(Error::NotFound("comment"))?;
    let actor = &access.actor;
    if (actor.kind(), actor.id()) != (&*comment.author.kind, Some(&*comment.author.id)) {
        return Err(Error::Forbidden("only its author edits a comment".into()));
    }
    let body = check_body(body)?;
    if body == comment.body {
        return Ok(());
    }
    tx.execute(
        "UPDATE frame_comments SET body = ?1, edited_at = ?2 WHERE id = ?3",
        (&body, Timestamp::now(), id),
    )?;
    written(tx, access, frame, id, &comment.body, &body)?;
    frame.record(tx, access, "comment_edited", json!({ "comment_id": id }))
}

fn set_resolved(
    tx: &WriteTx,
    access: &Access,
    frame: &Frame,
    thread: &Thread,
    resolved: bool,
) -> Result<()> {
    if resolved == thread.resolved_at.is_some() {
        return Ok(());
    }
    let id = &thread.comment.id;
    let by = resolved.then(|| (access.actor.kind(), access.actor.id()));
    tx.execute(
        "UPDATE frame_comments SET resolved_at = ?1, resolved_by_kind = ?2, resolved_by_id = ?3 WHERE id = ?4",
        (
            resolved.then(Timestamp::now),
            by.map(|(kind, _)| kind),
            by.and_then(|(_, id)| id),
            id,
        ),
    )?;
    let verb = if resolved {
        "comment_resolved"
    } else {
        "comment_reopened"
    };
    frame.record(tx, access, verb, json!({ "comment_id": id }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::plan_of;

    #[test]
    fn the_comments_of_a_frame_are_found_by_it() {
        for (state, index) in [
            (None, "frame_comments_by_frame (frame_id=?"),
            (Some(State::Open), "frame_comments_open (frame_id=?"),
            (Some(State::Resolved), "frame_comments_by_frame (frame_id=?"),
        ] {
            let plan = plan_of(&listing(state));
            assert!(plan.contains(index), "{state:?}: {plan}");
            assert!(!plan.contains("TEMP B-TREE"), "{plan}");
        }
        let plan = plan_of(NUMBERS);
        assert!(
            plan.contains("frame_comments_by_frame (frame_id=?"),
            "{plan}"
        );
        let plan = plan_of(MARKS);
        assert!(
            plan.contains("frame_comments_by_frame (frame_id=?"),
            "{plan}"
        );
        let plan = plan_of(&format!("{SELECT}{REPLIES}"));
        assert!(
            plan.contains("frame_comments_by_thread (reply_to=?)"),
            "{plan}"
        );
    }
}
