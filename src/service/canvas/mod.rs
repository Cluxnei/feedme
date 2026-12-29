//! Canvases: free surfaces with frames side by side, each a live page, HTML or SVG, that an agent publishes.
//!
//! - What a frame shows is its content, and every change to it is a version (`versions`). Its title, where it is and how large
//!   (`frames`) are not. A comment (`comments`) says which version it is about.
//! - Viewers read; members change everything here, comments included, as on the board.
//! - **A body is code that nobody has looked at.** Nothing here runs it, and no answer has it but as a piece of JSON or of
//!   text. What is searched is what can be read on it (`text`).
//! - Bodies stay in the workspace's file, and no version is ever deleted: so a body, the versions of a frame and all of a
//!   workspace's have a most that they can take (`Refusal`).

pub mod comments;
pub mod frames;
mod space;
mod text;
pub mod versions;

use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

use super::access::{Access, Actor, Role};
use super::events::NewEvent;
use super::projects::{self, ProjectRef, Projects, canvas_archived_at};
use super::wiki::{self, text::slugify};
use super::{check_text, new_id, query_all};
use crate::db::WriteTx;
use crate::page::{Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Error, Result};
pub use space::Area;

/// Of one version, in bytes.
pub const MAX_BODY: usize = 1024 * 1024;
/// Of all the versions of a frame: twenty of the largest, and some hundreds of a usual one.
pub const MAX_HISTORY: u64 = 20 * MAX_BODY as u64;
/// Not counting the archived ones. Whoever opens a canvas gets all of them, and each runs a page.
pub const MOST_FRAMES: usize = 200;
/// Of one comment. They are shown with it.
pub const MOST_REPLIES: usize = 100;
const NAME_MAX: usize = 60;

const MB: u64 = 1024 * 1024;

/// Why something is not done. Typed, so that each surface can say in its own words what to do about it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// How many bytes it has.
    #[error("a frame holds at most {} MB, and this has {:.1}", MAX_BODY as u64 / MB, *.0 as f64 / MB as f64)]
    BodyTooLarge(u64),
    #[error("this is no SVG image: it has to begin with <svg>")]
    NotSvg,
    /// How many bytes its versions take.
    #[error(
        "the versions of this frame take {:.1} MB, and would go over the {} MB that those of one frame can",
        *.0 as f64 / MB as f64,
        MAX_HISTORY / MB
    )]
    HistoryFull(u64),
    #[error(
        "the frames of this workspace, with all their versions, take {:.1} MB, and would go over the {} MB that they can",
        *used as f64 / MB as f64,
        most / MB
    )]
    WorkspaceFull { used: u64, most: u64 },
    #[error("a canvas has at most {MOST_FRAMES} frames that are not archived")]
    TooManyFrames,
    #[error("a comment has at most {MOST_REPLIES} replies: make another comment")]
    TooManyReplies,
    #[error("a canvas of this workspace has this slug")]
    SlugTaken,
    /// With its slug.
    #[error("the canvas {0} is archived: restore it first")]
    CanvasArchived(String),
    #[error("this frame is archived: restore it first")]
    FrameArchived,
}

impl Refusal {
    /// For `Error::reason`, and for programs that ask the API: which one it is.
    pub fn name(&self) -> &'static str {
        match self {
            Self::BodyTooLarge(_) => "frame_too_large",
            Self::NotSvg => "not_svg",
            Self::HistoryFull(_) => "frame_history_full",
            Self::WorkspaceFull { .. } => "canvases_full",
            Self::TooManyFrames => "too_many_frames",
            Self::TooManyReplies => "too_many_replies",
            Self::SlugTaken => "canvas_slug_taken",
            Self::CanvasArchived(_) => "canvas_archived",
            Self::FrameArchived => "frame_archived",
        }
    }

    /// The field that has to be given another way. None if what was asked for is understood, and refused.
    pub fn field(&self) -> Option<&'static str> {
        match self {
            Self::BodyTooLarge(_) | Self::NotSvg => Some("body"),
            _ => None,
        }
    }
}

/// What a frame's body is.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Html,
    Svg,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Svg => "svg",
        }
    }
}

impl ToSql for Kind {
    fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
        self.as_str().to_sql(a)
    }
}

impl FromSql for Kind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "html" => Ok(Self::Html),
            "svg" => Ok(Self::Svg),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

/// Everything about a canvas but its frames.
#[derive(Debug, Clone, Serialize)]
pub struct Canvas {
    pub id: String,
    /// Unique in the workspace. Any call that takes a canvas takes this or its id.
    pub slug: String,
    pub name: String,
    pub project: ProjectRef,
    /// Not counting the archived ones.
    pub frames: i64,
    /// On those frames, that nobody resolved.
    pub open_comments: i64,
    pub created_at: Timestamp,
    /// When something was last published on it.
    pub updated_at: Timestamp,
    /// Set while it is archived, itself or with its project.
    pub archived_at: Option<Timestamp>,
    /// Itself.
    #[serde(skip)]
    own_archived: bool,
}

/// Which canvas a frame is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CanvasRef {
    pub id: String,
    pub slug: String,
    pub name: String,
}

const CANVAS: &str = concat!(
    "SELECT cv.id, cv.slug, cv.name, cv.project_id, cv.created_at,
            (SELECT count(*) FROM frames WHERE canvas_id = cv.id AND archived_at IS NULL),
            (SELECT count(*) FROM frames fr JOIN frame_comments o ON o.frame_id = fr.id
             WHERE fr.canvas_id = cv.id AND fr.archived_at IS NULL AND o.reply_to IS NULL AND o.resolved_at IS NULL),
            max(cv.created_at, coalesce(
                (SELECT max(v.created_at) FROM frames fr
                 JOIN frame_versions v ON v.frame_id = fr.id AND v.number = fr.version WHERE fr.canvas_id = cv.id), 0)),
            ",
    canvas_archived_at!(),
    ", cv.archived_at IS NOT NULL
     FROM canvases cv"
);

fn from_row(row: &Row, projects: &Projects) -> rusqlite::Result<Canvas> {
    Ok(Canvas {
        id: row.get(0)?,
        slug: row.get(1)?,
        name: row.get(2)?,
        project: projects.of_row(&row.get::<_, String>(3)?)?,
        created_at: row.get(4)?,
        frames: row.get(5)?,
        open_comments: row.get(6)?,
        updated_at: row.get(7)?,
        archived_at: row.get(8)?,
        own_archived: row.get(9)?,
    })
}

/// The canvas of this workspace with that id or slug, archived or not.
fn find(connection: &Connection, access: &Access, reference: &str) -> Result<Canvas> {
    let projects = Projects::of(connection, access)?;
    connection
        .prepare_cached(&format!("{CANVAS} WHERE cv.id = ?1 OR cv.slug = ?1"))?
        .query_row([reference.nfc().to_string()], |row| {
            from_row(row, &projects)
        })
        .optional()?
        .ok_or(Error::NotFound("canvas"))
}

impl Canvas {
    fn must_be_active(&self) -> Result<()> {
        if self.project.archived {
            return Err(projects::Refusal::Archived(self.project.slug.clone()).into());
        }
        match self.archived_at {
            Some(_) => Err(Refusal::CanvasArchived(self.slug.clone()).into()),
            None => Ok(()),
        }
    }
}

fn record(tx: &WriteTx, access: &Access, id: &str, verb: &str, payload: Value) -> Result<()> {
    let event = NewEvent {
        verb,
        subject_type: "canvas",
        subject_id: id,
        payload,
    };
    tx.record(access, event).map(drop)
}

/// Narrows a listing.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Filter {
    /// By id or slug.
    pub project: Option<String>,
    /// Lists the archived ones, instead of the others.
    #[serde(default)]
    pub archived: bool,
}

/// The latest made first.
pub fn list(
    app: &App,
    actor: &Actor,
    slug: &str,
    filter: &Filter,
    page: &PageRequest,
) -> Result<Page<Canvas>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let projects = Projects::of(connection, access)?;
        let rows = query_all(
            connection,
            &format!(
                "{CANVAS} WHERE (?1 IS NULL OR cv.project_id = ?1) AND (?2 IS NULL OR cv.id < ?2)
                     AND ({} IS NOT NULL) = ?3
                 ORDER BY cv.id DESC LIMIT ?4",
                canvas_archived_at!()
            ),
            (
                projects.filter(filter.project.as_deref())?,
                page.after::<String>()?,
                filter.archived,
                page.fetch(),
            ),
            |row| from_row(row, &projects),
        )?;
        Ok(Page::build(rows, page, |canvas| canvas.id.clone()))
    })
}

pub fn get(app: &App, actor: &Actor, slug: &str, canvas: &str) -> Result<Canvas> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        find(connection, access, canvas)
    })
}

/// The project that a canvas is in now.
pub fn project_of(app: &App, actor: &Actor, slug: &str, canvas: &str) -> Result<ProjectRef> {
    Ok(get(app, actor, slug, canvas)?.project)
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewCanvas {
    pub name: String,
    /// Made from the name if missing.
    pub slug: Option<String>,
    /// By id or slug. The only one if None: with several, it has to be said.
    pub project: Option<String>,
}

pub fn create(app: &App, actor: &Actor, slug: &str, new: NewCanvas) -> Result<Canvas> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let name = check_text("name", &new.name, NAME_MAX)?;
        let project = Projects::of(tx, access)?.for_new(new.project.as_deref())?;
        let canvas_slug = match new.slug {
            Some(slug) => check_slug(tx, slug)?,
            None => slug_from(tx, &name)?,
        };
        let id = new_id();
        tx.execute(
            "INSERT INTO canvases (id, project_id, name, slug, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            (&id, &project.id, &name, &canvas_slug, Timestamp::now()),
        )?;
        let payload = json!({ "name": name, "slug": canvas_slug });
        record(tx, access, &id, "created", payload)?;
        find(tx, access, &id)
    })
}

/// What to change; None leaves it as it is. Archiving and restoring go alone.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanvasPatch {
    pub name: Option<String>,
    /// The one before is free at once, and finds nothing any more.
    pub slug: Option<String>,
    pub archived: Option<bool>,
}

pub fn update(
    app: &App,
    actor: &Actor,
    slug: &str,
    canvas: &str,
    patch: CanvasPatch,
) -> Result<Canvas> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let canvas = find(tx, access, canvas)?;
        match patch {
            CanvasPatch {
                name: None,
                slug: None,
                archived: Some(archived),
            } => set_archived(tx, access, &canvas, archived)?,
            CanvasPatch {
                name,
                slug,
                archived: None,
            } if name.is_some() || slug.is_some() => {
                canvas.must_be_active()?;
                rename(tx, access, &canvas, name, slug)?;
            }
            _ => {
                return Err(Error::BadRequest(
                    "give name, slug or both, or archived alone".into(),
                ));
            }
        }
        find(tx, access, &canvas.id)
    })
}

fn rename(
    tx: &WriteTx,
    access: &Access,
    canvas: &Canvas,
    name: Option<String>,
    slug: Option<String>,
) -> Result<()> {
    let name = match name {
        Some(name) => check_text("name", &name, NAME_MAX)?,
        None => canvas.name.clone(),
    };
    let slug = match slug {
        Some(slug) if slug != canvas.slug => check_slug(tx, slug)?,
        _ => canvas.slug.clone(),
    };
    tx.execute(
        "UPDATE canvases SET name = ?1, slug = ?2 WHERE id = ?3",
        (&name, &slug, &canvas.id),
    )?;
    if name != canvas.name {
        let payload = json!({ "from": canvas.name, "name": name });
        record(tx, access, &canvas.id, "renamed", payload)?;
    }
    if slug != canvas.slug {
        let payload = json!({ "name": name, "from": canvas.slug, "to": slug });
        record(tx, access, &canvas.id, "slug_changed", payload)?;
    }
    Ok(())
}

/// Its own date alone: one that is archived with its project comes back with it, and not by itself.
fn set_archived(tx: &WriteTx, access: &Access, canvas: &Canvas, archived: bool) -> Result<()> {
    if archived == canvas.own_archived {
        return Ok(());
    }
    if canvas.project.archived {
        return Err(projects::Refusal::Archived(canvas.project.slug.clone()).into());
    }
    tx.execute(
        "UPDATE canvases SET archived_at = ?1 WHERE id = ?2",
        (archived.then(Timestamp::now), &canvas.id),
    )?;
    let verb = if archived { "archived" } else { "unarchived" };
    let payload = json!({ "name": canvas.name, "slug": canvas.slug });
    record(tx, access, &canvas.id, verb, payload)
}

// ---- Slugs ----

fn is_taken(connection: &Connection, slug: &str) -> Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM canvases WHERE slug = ?1)";
    Ok(connection
        .prepare_cached(sql)?
        .query_row([slug], |row| row.get(0))?)
}

fn check_slug(connection: &Connection, slug: String) -> Result<String> {
    wiki::check_slug(&slug)?;
    // It would open another one than the one with this id.
    if uuid::Uuid::try_parse(&slug).is_ok() {
        return Err(Error::invalid("slug", "must not look like an id"));
    }
    match is_taken(connection, &slug)? {
        true => Err(Refusal::SlugTaken.into()),
        false => Ok(slug),
    }
}

/// A free one made from the name, numbered if need be.
fn slug_from(connection: &Connection, name: &str) -> Result<String> {
    // With room for a number in the 64 characters that one can have.
    let base: String = slugify(name).chars().take(58).collect();
    let mut base = base.trim_end_matches('-').to_owned();
    if base.is_empty() || uuid::Uuid::try_parse(&base).is_ok() {
        base = "canvas".into();
    }
    let mut slug = base.clone();
    let mut n = 2;
    while is_taken(connection, &slug)? {
        slug = format!("{base}-{n}");
        n += 1;
    }
    Ok(slug)
}

/// How many bytes the bodies of the workspace take, with every version.
fn used(connection: &Connection) -> Result<u64> {
    let sum: i64 = connection
        .prepare_cached("SELECT coalesce(sum(size), 0) FROM frame_versions")?
        .query_row([], |row| row.get(0))?;
    Ok(sum as u64)
}

#[cfg(test)]
mod tests {
    use crate::service::plan_of;

    #[test]
    fn what_versions_take_is_summed_from_an_index() {
        for sql in [
            "SELECT coalesce(sum(size), 0) FROM frame_versions",
            super::versions::TAKEN,
        ] {
            let plan = plan_of(sql);
            assert!(
                plan.contains("COVERING INDEX frame_versions_by_size"),
                "{plan}"
            );
        }
    }

    #[test]
    fn a_canvas_counts_only_its_own() {
        let plan = plan_of(&format!(
            "{} WHERE cv.id = ?1 OR cv.slug = ?1",
            super::CANVAS
        ));
        for step in ["SCAN frames", "SCAN fr", "SCAN o", "SCAN v", "SCAN cv"] {
            assert!(
                !plan.lines().any(|line| line.trim().starts_with(step)),
                "{step}: {plan}"
            );
        }
    }
}
