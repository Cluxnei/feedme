//! What frames show, version after version: publishing one, reading them, and going back.

use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::frames::{Frame, find};
use super::{Kind, MAX_BODY, MAX_HISTORY, Refusal, text, used};
use crate::db::WriteTx;
use crate::page::{Page, PageRequest};
use crate::service::access::{Access, Actor, Role};
use crate::service::events::EventActor;
use crate::service::query_all;
use crate::service::search::Entry;
use crate::service::wiki::{Replace, Restore, check_summary, text::replace, unix_lines};
use crate::time::Timestamp;
use crate::{App, Error, Result};

/// A version without its text.
#[derive(Debug, Clone, Serialize)]
pub struct VersionInfo {
    pub version: i64,
    /// The body's length in bytes.
    pub size: i64,
    pub summary: Option<String>,
    /// The version whose body this one brought back.
    pub restored_from: Option<i64>,
    pub author: EventActor,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, Serialize)]
pub struct Version {
    #[serde(flatten)]
    pub info: VersionInfo,
    pub kind: Kind,
    pub body: String,
}

const INFO: &str =
    "SELECT number, size, summary, restored_from, author_kind, author_id, author_name, created_at";

fn from_row(row: &Row) -> rusqlite::Result<VersionInfo> {
    Ok(VersionInfo {
        version: row.get(0)?,
        size: row.get(1)?,
        summary: row.get(2)?,
        restored_from: row.get(3)?,
        author: EventActor {
            kind: row.get(4)?,
            id: row.get(5)?,
            name: row.get(6)?,
        },
        created_at: row.get(7)?,
    })
}

fn load(connection: &Connection, frame: &Frame, number: i64) -> Result<Version> {
    connection
        .prepare_cached(&format!(
            "{INFO}, body FROM frame_history WHERE frame_id = ?1 AND number = ?2"
        ))?
        .query_row((&frame.id, number), |row| {
            Ok(Version {
                info: from_row(row)?,
                kind: frame.kind,
                body: row.get(8)?,
            })
        })
        .optional()?
        .ok_or(Error::NotFound("version"))
}

/// Of the current version.
pub(super) fn body_of(connection: &Connection, frame: &Frame) -> Result<String> {
    load(connection, frame, frame.version).map(|version| version.body)
}

/// Newest first.
pub fn versions(
    app: &App,
    actor: &Actor,
    slug: &str,
    frame: &str,
    page: &PageRequest,
) -> Result<Page<VersionInfo>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let frame = find(connection, access, frame)?;
        let rows = query_all(
            connection,
            &format!(
                "{INFO} FROM frame_history
                 WHERE frame_id = ?1 AND (?2 IS NULL OR number < ?2) ORDER BY number DESC LIMIT ?3"
            ),
            (&frame.id, page.after::<i64>()?, page.fetch()),
            from_row,
        )?;
        Ok(Page::build(rows, page, |version| version.version))
    })
}

pub fn version(app: &App, actor: &Actor, slug: &str, frame: &str, number: i64) -> Result<Version> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let frame = find(connection, access, frame)?;
        load(connection, &frame, number)
    })
}

/// A new version: the whole body, or what changes in it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publish {
    /// The version this one was made from. It is refused if that is no longer the current one.
    pub base_version: i64,
    pub body: Option<String>,
    pub replace: Option<Replace>,
    pub summary: Option<String>,
}

/// Publishes a version. One that is the same as the current one saves and records nothing.
pub fn publish(app: &App, actor: &Actor, slug: &str, frame: &str, new: Publish) -> Result<Frame> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let frame = find(tx, access, frame)?;
        frame.must_be_at(new.base_version)?;
        let now = body_of(tx, &frame)?;
        let body = match (&new.body, &new.replace) {
            (Some(body), None) => unix_lines(body),
            (None, Some(Replace { old, new })) => {
                replace(&now, &unix_lines(old), &unix_lines(new))?
            }
            _ => {
                return Err(Error::BadRequest(
                    "give body, the whole of it, or replace".into(),
                ));
            }
        };
        let draft = Draft {
            body: check_body(body, frame.kind)?,
            summary: check_summary(new.summary.as_deref())?,
            restored_from: None,
        };
        if draft.body == now {
            return Ok(frame);
        }
        publish_draft(tx, app, access, &frame, &draft)
    })
}

/// Saves an old version's body as a new version. Nothing, if it is the current one.
pub fn restore(
    app: &App,
    actor: &Actor,
    slug: &str,
    frame: &str,
    number: i64,
    how: Restore,
) -> Result<Frame> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let frame = find(tx, access, frame)?;
        frame.must_be_at(how.base_version)?;
        let old = load(tx, &frame, number)?;
        if old.body == body_of(tx, &frame)? {
            return Ok(frame);
        }
        let draft = Draft {
            body: old.body,
            summary: check_summary(how.summary.as_deref())?,
            restored_from: Some(number),
        };
        publish_draft(tx, app, access, &frame, &draft)
    })
}

fn publish_draft(
    tx: &WriteTx,
    app: &App,
    access: &Access,
    frame: &Frame,
    draft: &Draft,
) -> Result<Frame> {
    let number = frame.version + 1;
    let names = (&*frame.id, &*frame.title, frame.kind);
    save(tx, app, access, names, number, draft)?;
    let mut more = json!({ "version": number, "summary": draft.summary });
    let verb = match draft.restored_from {
        Some(from) => {
            more["restored_from"] = from.into();
            "restored"
        }
        None => "published",
    };
    frame.record(tx, access, verb, more)?;
    find(tx, access, &frame.id)
}

pub(super) struct Draft {
    /// As `check_body` lets it through.
    pub body: String,
    pub summary: Option<String>,
    pub restored_from: Option<i64>,
}

pub(super) fn check_body(body: String, kind: Kind) -> Result<String> {
    if body.trim().is_empty() {
        return Err(Error::invalid("body", "must not be empty"));
    }
    if body.len() > MAX_BODY {
        return Err(Refusal::BodyTooLarge(body.len() as u64).into());
    }
    if kind == Kind::Svg && !text::is_svg(&body) {
        return Err(Refusal::NotSvg.into());
    }
    Ok(body)
}

/// What the versions of a frame take.
pub(super) const TAKEN: &str =
    "SELECT coalesce(sum(size), 0) FROM frame_versions WHERE frame_id = ?1";

/// Saves a version, if there is room for it, and what can be found by it. The frame's row must exist.
pub(super) fn save(
    tx: &WriteTx,
    app: &App,
    access: &Access,
    (id, title, kind): (&str, &str, Kind),
    number: i64,
    draft: &Draft,
) -> Result<()> {
    let size = draft.body.len() as u64;
    let taken: i64 = tx
        .prepare_cached(TAKEN)?
        .query_row([id], |row| row.get(0))?;
    if taken as u64 + size > MAX_HISTORY {
        return Err(Refusal::HistoryFull(taken as u64).into());
    }
    let (used, most) = (used(tx)?, app.config().max_canvases_total);
    if used + size > most {
        return Err(Refusal::WorkspaceFull { used, most }.into());
    }
    tx.execute(
        "INSERT INTO frame_versions (frame_id, number, size, summary, restored_from,
                                     author_kind, author_id, created_at, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        (
            id,
            number,
            size as i64,
            &draft.summary,
            draft.restored_from,
            access.actor.kind(),
            access.actor.id(),
            Timestamp::now(),
            &draft.body,
        ),
    )?;
    tx.execute("UPDATE frames SET version = ?2 WHERE id = ?1", (id, number))?;
    index(tx, access, (id, title, kind), &draft.body)
}

pub(super) fn index(
    tx: &WriteTx,
    access: &Access,
    (id, title, kind): (&str, &str, Kind),
    body: &str,
) -> Result<()> {
    let entry = Entry {
        kind: "frame",
        subject_id: id,
        title,
        body: &text::visible(body, kind),
    };
    tx.index(access, entry)
}
