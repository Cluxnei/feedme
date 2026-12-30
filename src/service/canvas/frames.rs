//! Frames: what there is to say of them but their text, where they are, and putting them away.

use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::space::{self, Area};
use super::versions::{Draft, check_body, save};
use super::{Canvas, CanvasRef, Kind, MOST_FRAMES, Refusal};
use crate::db::WriteTx;
use crate::page::{Page, PageRequest};
use crate::service::access::{Access, Actor, Role};
use crate::service::board::cards::Link;
use crate::service::board::frames as links;
use crate::service::events::{EventActor, NewEvent};
use crate::service::projects::{self, ProjectRef, Projects, frame_archived_at};
use crate::service::wiki::{check_summary, unix_lines};
use crate::service::{check_text, new_id, query_all};
use crate::time::Timestamp;
use crate::{App, Error, Result};

const TITLE_MAX: usize = 200;
/// A screen of a computer.
const WIDTH: i64 = 1280;
const HEIGHT: i64 = 800;

/// Everything about a frame but its text.
#[derive(Debug, Clone, Serialize)]
pub struct Frame {
    pub id: String,
    pub title: String,
    pub kind: Kind,
    pub canvas: CanvasRef,
    /// Its canvas's.
    pub project: ProjectRef,
    #[serde(flatten)]
    pub area: Area,
    pub version: i64,
    /// The body's length in bytes.
    pub size: i64,
    pub author: EventActor,
    pub created_at: Timestamp,
    /// Who published the current version, and when.
    pub updated_by: EventActor,
    pub updated_at: Timestamp,
    /// Those that nobody resolved, without their replies.
    pub open_comments: i64,
    /// Set while it is archived, itself or with its canvas or project.
    pub archived_at: Option<Timestamp>,
    /// Itself, and its canvas.
    #[serde(skip)]
    own_archived: bool,
    #[serde(skip)]
    canvas_archived: bool,
}

/// Enough to link to a frame.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameRef {
    pub id: String,
    pub title: String,
    /// The slug of its canvas.
    pub canvas: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
}

impl From<&Frame> for FrameRef {
    fn from(frame: &Frame) -> Self {
        Self {
            id: frame.id.clone(),
            title: frame.title.clone(),
            canvas: frame.canvas.slug.clone(),
            archived: frame.archived_at.is_some(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct FrameView {
    #[serde(flatten)]
    pub frame: Frame,
    /// The cards linked to it.
    pub cards: Vec<Link>,
    /// Only if it was asked for: it can be long.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

const FRAME: &str = concat!(
    "SELECT fr.id, fr.title, fr.kind, cv.id, cv.slug, cv.name, cv.project_id, fr.x, fr.y, fr.width, fr.height,
            fr.version, now.size, first.author_kind, first.author_id, first.author_name, first.created_at,
            now.author_kind, now.author_id, now.author_name, now.created_at,
            (SELECT count(*) FROM frame_comments o
             WHERE o.frame_id = fr.id AND o.reply_to IS NULL AND o.resolved_at IS NULL),
            ",
    frame_archived_at!(),
    ", fr.archived_at IS NOT NULL, cv.archived_at IS NOT NULL
     FROM frames fr JOIN canvases cv ON cv.id = fr.canvas_id
     JOIN frame_history now ON now.frame_id = fr.id AND now.number = fr.version
     JOIN frame_history first ON first.frame_id = fr.id AND first.number = 1"
);

fn from_row(row: &Row, projects: &Projects) -> rusqlite::Result<Frame> {
    let author = |at: usize| -> rusqlite::Result<EventActor> {
        Ok(EventActor {
            kind: row.get(at)?,
            id: row.get(at + 1)?,
            name: row.get(at + 2)?,
        })
    };
    Ok(Frame {
        id: row.get(0)?,
        title: row.get(1)?,
        kind: row.get(2)?,
        canvas: CanvasRef {
            id: row.get(3)?,
            slug: row.get(4)?,
            name: row.get(5)?,
        },
        project: projects.of_row(&row.get::<_, String>(6)?)?,
        area: Area {
            x: row.get(7)?,
            y: row.get(8)?,
            width: row.get(9)?,
            height: row.get(10)?,
        },
        version: row.get(11)?,
        size: row.get(12)?,
        author: author(13)?,
        created_at: row.get(16)?,
        updated_by: author(17)?,
        updated_at: row.get(20)?,
        open_comments: row.get(21)?,
        archived_at: row.get(22)?,
        own_archived: row.get(23)?,
        canvas_archived: row.get(24)?,
    })
}

/// The frame with that id, archived or not. The file has those of this workspace alone.
pub(in crate::service) fn find(
    connection: &Connection,
    access: &Access,
    id: &str,
) -> Result<Frame> {
    let projects = Projects::of(connection, access)?;
    connection
        .prepare_cached(&format!("{FRAME} WHERE fr.id = ?1"))?
        .query_row([id], |row| from_row(row, &projects))
        .optional()?
        .ok_or(Error::NotFound("frame"))
}

impl Frame {
    fn must_be_on_active_canvas(&self) -> Result<()> {
        if self.project.archived {
            return Err(projects::Refusal::Archived(self.project.slug.clone()).into());
        }
        match self.canvas_archived {
            true => Err(Refusal::CanvasArchived(self.canvas.slug.clone()).into()),
            false => Ok(()),
        }
    }

    /// Refuses what is archived, itself or with what it is in, and says which it is.
    pub fn must_be_active(&self) -> Result<()> {
        self.must_be_on_active_canvas()?;
        match self.own_archived {
            true => Err(Refusal::FrameArchived.into()),
            false => Ok(()),
        }
    }

    /// For something made on version `base`.
    pub(super) fn must_be_at(&self, base: i64) -> Result<()> {
        self.must_be_active()?;
        if base == self.version {
            return Ok(());
        }
        Err(Error::Stale {
            base,
            current: self.version,
        })
    }

    /// Records what was done to it: which frame, on which canvas, and what `more` there is to say.
    pub(super) fn record(
        &self,
        tx: &WriteTx,
        access: &Access,
        verb: &str,
        more: Value,
    ) -> Result<()> {
        let mut payload = json!({ "title": self.title, "canvas": self.canvas });
        if let (Value::Object(payload), Value::Object(more)) = (&mut payload, more) {
            payload.extend(more);
        }
        let event = NewEvent {
            verb,
            subject_type: "frame",
            subject_id: &self.id,
            payload,
        };
        tx.record(access, event).map(drop)
    }
}

pub fn get(app: &App, actor: &Actor, slug: &str, frame: &str, body: bool) -> Result<FrameView> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let frame = find(connection, access, frame)?;
        let body = match body {
            true => Some(super::versions::body_of(connection, &frame)?),
            false => None,
        };
        Ok(FrameView {
            cards: links::cards_of(connection, &frame.id)?,
            body,
            frame,
        })
    })
}

/// The frames of a canvas, in the order in which they were made. The archived ones instead, if `archived`: those that
/// are so themselves, or all of them on an archived canvas.
pub fn list(
    app: &App,
    actor: &Actor,
    slug: &str,
    canvas: &str,
    archived: bool,
    page: &PageRequest,
) -> Result<Page<Frame>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let canvas = super::find(connection, access, canvas)?;
        let projects = Projects::of(connection, access)?;
        let rows = query_all(
            connection,
            &format!(
                "{FRAME} WHERE fr.canvas_id = ?1 AND (?2 IS NULL OR fr.id > ?2) AND ({} IS NOT NULL) = ?3
                 ORDER BY fr.id LIMIT ?4",
                frame_archived_at!()
            ),
            (
                &canvas.id,
                page.after::<String>()?,
                archived,
                page.fetch(),
            ),
            |row| from_row(row, &projects),
        )?;
        Ok(Page::build(rows, page, |frame| frame.id.clone()))
    })
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewFrame {
    pub title: String,
    #[serde(default)]
    pub kind: Kind,
    pub body: String,
    /// Both or neither: the server then finds a place beside the others.
    pub x: Option<i64>,
    pub y: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// Of the first version, for the frame's history.
    pub summary: Option<String>,
    /// A card to link it to, by id or key.
    pub card: Option<String>,
}

pub fn create(app: &App, actor: &Actor, slug: &str, canvas: &str, new: NewFrame) -> Result<Frame> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let title = check_text("title", &new.title, TITLE_MAX)?;
        let draft = Draft {
            body: check_body(unix_lines(&new.body), new.kind)?,
            summary: check_summary(new.summary.as_deref())?,
            restored_from: None,
        };
        let canvas = super::find(tx, access, canvas)?;
        canvas.must_be_active()?;
        must_have_room(&canvas)?;
        let (width, height) = (new.width.unwrap_or(WIDTH), new.height.unwrap_or(HEIGHT));
        space::check_size(width, height)?;
        let area = match (new.x, new.y) {
            (Some(x), Some(y)) => Area {
                x,
                y,
                width,
                height,
            },
            (None, None) => space::free(&areas(tx, &canvas.id)?, width, height),
            _ => return Err(half("x", "y")),
        };
        let area = area.check()?;
        let id = new_id();
        tx.execute(
            "INSERT INTO frames (id, canvas_id, title, kind, version, x, y, width, height, created_at)
             VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7, ?8, ?9)",
            (
                &id,
                &canvas.id,
                &title,
                new.kind,
                area.x,
                area.y,
                area.width,
                area.height,
                Timestamp::now(),
            ),
        )?;
        save(tx, app, access, (&id, &title, new.kind), 1, &draft)?;
        let frame = find(tx, access, &id)?;
        let more = json!({ "kind": new.kind, "summary": draft.summary });
        frame.record(tx, access, "created", more)?;
        if let Some(card) = &new.card {
            links::link_new(tx, access, card, &(&frame).into())?;
        }
        Ok(frame)
    })
}

/// One of two that only say something together.
pub(super) fn half(one: &str, other: &str) -> Error {
    Error::BadRequest(format!("give both {one} and {other}, or neither"))
}

/// For one frame more.
fn must_have_room(canvas: &Canvas) -> Result<()> {
    match canvas.frames >= MOST_FRAMES as i64 {
        true => Err(Refusal::TooManyFrames.into()),
        false => Ok(()),
    }
}

/// Where the frames of a canvas are, but for the archived ones.
fn areas(connection: &Connection, canvas_id: &str) -> Result<Vec<Area>> {
    query_all(
        connection,
        "SELECT x, y, width, height FROM frames WHERE canvas_id = ?1 AND archived_at IS NULL ORDER BY id",
        [canvas_id],
        |row| {
            Ok(Area {
                x: row.get(0)?,
                y: row.get(1)?,
                width: row.get(2)?,
                height: row.get(3)?,
            })
        },
    )
}

/// What to change; None leaves it as it is. Archiving and restoring go alone. None of it makes a version.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FramePatch {
    pub title: Option<String>,
    pub x: Option<i64>,
    pub y: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub archived: Option<bool>,
}

pub fn update(
    app: &App,
    actor: &Actor,
    slug: &str,
    frame: &str,
    patch: FramePatch,
) -> Result<Frame> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let frame = find(tx, access, frame)?;
        let FramePatch {
            title,
            x,
            y,
            width,
            height,
            archived,
        } = patch;
        let places = [x, y, width, height].iter().any(Option::is_some);
        match (archived, title.is_some() || places) {
            (Some(archived), false) => set_archived(tx, access, &frame, archived)?,
            (None, true) => {
                frame.must_be_active()?;
                if let Some(title) = title {
                    rename(tx, access, &frame, &title)?;
                }
                let to = Area {
                    x: x.unwrap_or(frame.area.x),
                    y: y.unwrap_or(frame.area.y),
                    width: width.unwrap_or(frame.area.width),
                    height: height.unwrap_or(frame.area.height),
                };
                place(tx, access, &frame, to.check()?)?;
            }
            _ => {
                return Err(Error::BadRequest(
                    "give title, x, y, width or height, or some of them, or archived alone".into(),
                ));
            }
        }
        find(tx, access, &frame.id)
    })
}

fn rename(tx: &WriteTx, access: &Access, frame: &Frame, title: &str) -> Result<()> {
    let title = check_text("title", title, TITLE_MAX)?;
    if title == frame.title {
        return Ok(());
    }
    tx.execute(
        "UPDATE frames SET title = ?1 WHERE id = ?2",
        (&title, &frame.id),
    )?;
    let body = super::versions::body_of(tx, frame)?;
    super::versions::index(tx, access, (&frame.id, &title, frame.kind), &body)?;
    let more = json!({ "from": frame.title, "title": title });
    frame.record(tx, access, "renamed", more)
}

/// Whoever watches the canvas sees it at once. The lists of events leave it out (`events::list`): somebody who tidies up
/// moves things all the time, and that tells nobody anything.
fn place(tx: &WriteTx, access: &Access, frame: &Frame, to: Area) -> Result<()> {
    if to == frame.area {
        return Ok(());
    }
    tx.execute(
        "UPDATE frames SET x = ?1, y = ?2, width = ?3, height = ?4 WHERE id = ?5",
        (to.x, to.y, to.width, to.height, &frame.id),
    )?;
    frame.record(
        tx,
        access,
        "placed",
        json!({ "from": frame.area, "to": to }),
    )
}

/// Its own date alone, as that of a canvas.
fn set_archived(tx: &WriteTx, access: &Access, frame: &Frame, archived: bool) -> Result<()> {
    if archived == frame.own_archived {
        return Ok(());
    }
    frame.must_be_on_active_canvas()?;
    if !archived {
        must_have_room(&super::find(tx, access, &frame.canvas.id)?)?;
    }
    tx.execute(
        "UPDATE frames SET archived_at = ?1 WHERE id = ?2",
        (archived.then(Timestamp::now), &frame.id),
    )?;
    let verb = if archived { "archived" } else { "unarchived" };
    frame.record(tx, access, verb, json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::plan_of;

    #[test]
    fn the_frames_of_a_canvas_are_found_by_it() {
        let plan = plan_of(&format!(
            "{FRAME} WHERE fr.canvas_id = ?1 AND (?2 IS NULL OR fr.id > ?2) ORDER BY fr.id LIMIT ?4"
        ));
        assert!(plan.contains("frames_by_canvas (canvas_id=?)"), "{plan}");
        assert!(plan.contains("INDEX frame_comments_open"), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }
}
