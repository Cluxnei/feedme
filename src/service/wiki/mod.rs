//! The wiki: versioned markdown pages, in a tree or loose.
//!
//! A page's title and body are its content, and every change to them is a version (`versions`).
//! Where it is (`tree`), its slug and its labels are not: they have events, but no version.

pub mod formulas;
pub mod text;
mod tree;
mod versions;

use std::collections::HashMap;

use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::json;
use unicode_normalization::UnicodeNormalization;

use super::access::{Access, Actor, Role};
use super::attachments::{self, FileRef};
use super::board::cards::Link;
use super::board::mentions::{self, Source, Where};
use super::board::pages;
use super::events::{EventActor, NewEvent};
use super::projects::{self, ProjectRef, Projects, page_archived_at};
use super::search::Entry;
use super::{check_labels, check_text, clean_text, new_id, query_all};
use crate::db::WriteTx;
use crate::page::{Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Error, Result};
use text::{Heading, slugify};
pub use tree::{Move, TreeNode, ancestors, archive, move_to, top, tree, tree_of, unarchive};
pub use versions::{
    Comparison, Restore, Version, VersionInfo, compare, restore, version, versions,
};

/// In bytes. Every version keeps the whole body.
pub(super) const MAX_BODY: usize = 512 * 1024;
/// The most pages that one can link to. Each is a row, written while nobody else can write.
const MAX_LINKS: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    /// In the tree.
    #[default]
    Wiki,
    /// A report or a note outside it.
    Loose,
}

impl ToSql for Place {
    fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
        match self {
            Self::Wiki => "wiki",
            Self::Loose => "loose",
        }
        .to_sql(a)
    }
}

impl FromSql for Place {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "wiki" => Ok(Self::Wiki),
            "loose" => Ok(Self::Loose),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

/// Everything about a page but its text.
#[derive(Debug, Clone, Serialize)]
pub struct PageInfo {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub project: ProjectRef,
    pub labels: Vec<String>,
    pub place: Place,
    /// The parent's slug.
    pub parent: Option<String>,
    /// Among its siblings, from 0. Null for a loose page.
    pub position: Option<i64>,
    pub version: i64,
    /// The body's length in characters.
    pub size: i64,
    pub author: EventActor,
    pub created_at: Timestamp,
    /// Who saved the current version, and when.
    pub updated_by: EventActor,
    pub updated_at: Timestamp,
    /// Set while it is archived, itself or with its project.
    pub archived_at: Option<Timestamp>,
}

/// Enough to link to a page.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageRef {
    pub id: String,
    pub slug: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
}

impl From<&PageInfo> for PageRef {
    fn from(info: &PageInfo) -> Self {
        Self {
            id: info.id.clone(),
            slug: info.slug.clone(),
            title: info.title.clone(),
            archived: info.archived_at.is_some(),
        }
    }
}

/// How much of a page to read.
#[derive(Debug, Clone, Default)]
pub enum View {
    #[default]
    Full,
    Outline,
    /// Under the heading with this text or anchor.
    Section(String),
}

#[derive(Debug, Serialize)]
pub struct PageView {
    #[serde(flatten)]
    pub info: PageInfo,
    /// The cards linked to it.
    pub cards: Vec<Link>,
    /// The cards that its text mentions, by their keys. Whatever `content` has, of all of it.
    pub mentions: Vec<Link>,
    /// In the order they were attached.
    pub attachments: Vec<FileRef>,
    #[serde(flatten)]
    pub content: Content,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Content {
    Body(String),
    Outline(Vec<Heading>),
    Section(Section),
}

#[derive(Debug, Serialize)]
pub struct Section {
    #[serde(flatten)]
    pub heading: Heading,
    /// Without the heading's own line, as `Edit::section` takes it.
    pub body: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewPage {
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Made from the title if missing.
    pub slug: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub place: Place,
    /// By id or slug. That of `parent` if None, or the only one: with several, one of the two has to be said.
    pub project: Option<String>,
    /// None is the top of the project's tree.
    pub parent: Option<String>,
    /// None is after its siblings.
    pub position: Option<usize>,
    /// A card to link it to, by id or key.
    pub card: Option<String>,
}

/// A change to the content: a new title, and at most one of the ways to change the body.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    /// The version this edit was made on. The edit is refused if it is no longer the current one.
    pub base_version: i64,
    pub summary: Option<String>,
    pub title: Option<String>,
    /// The whole new body.
    pub body: Option<String>,
    /// A new block at the end.
    pub append: Option<String>,
    pub replace: Option<Replace>,
    pub section: Option<NewSection>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replace {
    /// Must be in the body exactly once.
    pub old: String,
    pub new: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewSection {
    /// The text or the anchor of the heading, which stays.
    pub heading: String,
    /// Replaces everything under it, subsections included.
    pub body: String,
}

/// Narrows a listing.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Filter {
    /// By id or slug.
    pub project: Option<String>,
    pub place: Option<Place>,
    pub label: Option<String>,
    /// Lists the archived pages, instead of the others.
    #[serde(default)]
    pub archived: bool,
}

const INFO: &str = concat!(
    "
    SELECT p.id, p.slug, now.title, p.place, parent.slug, p.position, p.version, now.size,
           first.author_kind, first.author_id, first.author_name, first.created_at,
           now.author_kind, now.author_id, now.author_name, now.created_at, ",
    page_archived_at!(),
    ",
           (SELECT json_group_array(label ORDER BY label) FROM page_labels WHERE page_id = p.id),
           p.project_id
    FROM pages p
    JOIN page_history now ON now.page_id = p.id AND now.number = p.version
    JOIN page_history first ON first.page_id = p.id AND first.number = 1
    LEFT JOIN pages parent ON parent.id = p.parent_id"
);

/// Which pages a listing shows, before all there is to say of them.
const LATEST: &str = concat!(
    "
    SELECT p.id FROM pages p JOIN page_versions v ON v.page_id = p.id AND v.number = p.version
    WHERE (?1 IS NULL OR p.project_id = ?1)
      AND (?2 IS NULL OR (v.created_at, p.id) < (?2, ?3))
      AND (?4 IS NULL OR p.place = ?4)
      AND (?5 IS NULL OR EXISTS (SELECT 1 FROM page_labels WHERE page_id = p.id AND label = ?5))
      AND (",
    page_archived_at!(),
    " IS NOT NULL) = ?6
    ORDER BY v.created_at DESC, p.id DESC LIMIT ?7"
);

/// Starts from the links, and not from the pages of the workspace.
const BACKLINKS: &str = concat!(
    "SELECT p.id, p.slug, v.title, 0 FROM pages p
     JOIN page_versions v ON v.page_id = p.id AND v.number = p.version
     WHERE ",
    page_archived_at!(),
    " IS NULL AND p.id <> ?2
       AND p.id IN (SELECT l.source_id FROM page_names n JOIN page_links l ON l.target = n.name
                    WHERE n.page_id = ?2
                    UNION ALL
                    SELECT l.source_id FROM json_each(?6) t JOIN page_links l ON l.target = t.value)
       AND (?3 IS NULL OR (v.title, p.id) > (?3, ?4))
     ORDER BY v.title, p.id LIMIT ?5"
);

/// Each name by itself: without the CROSS, SQLite goes through all the names there are for each.
const LINKED: &str = concat!(
    "SELECT p.id, p.slug, v.title, ",
    page_archived_at!(),
    " IS NOT NULL, n.name
     FROM json_each(?2) wanted
     CROSS JOIN page_names n ON n.project_id = ?1 AND n.name = wanted.value
     JOIN pages p ON p.id = n.page_id
     JOIN page_versions v ON v.page_id = p.id AND v.number = p.version"
);

fn info_from_row(row: &Row, projects: &Projects) -> rusqlite::Result<PageInfo> {
    let labels: String = row.get(17)?;
    Ok(PageInfo {
        id: row.get(0)?,
        slug: row.get(1)?,
        title: row.get(2)?,
        project: projects.of_row(&row.get::<_, String>(18)?)?,
        labels: serde_json::from_str(&labels).unwrap_or_default(),
        place: row.get(3)?,
        parent: row.get(4)?,
        position: row.get(5)?,
        version: row.get(6)?,
        size: row.get(7)?,
        author: author_from_row(row, 8)?,
        created_at: row.get(11)?,
        updated_by: author_from_row(row, 12)?,
        updated_at: row.get(15)?,
        archived_at: row.get(16)?,
    })
}

/// The author in three columns of `page_history`, from `at` on.
fn author_from_row(row: &Row, at: usize) -> rusqlite::Result<EventActor> {
    Ok(EventActor {
        kind: row.get(at)?,
        id: row.get(at + 1)?,
        name: row.get(at + 2)?,
    })
}

fn info(connection: &Connection, access: &Access, id: &str) -> Result<PageInfo> {
    let projects = Projects::of(connection, access)?;
    Ok(connection
        .prepare_cached(&format!("{INFO} WHERE p.id = ?1"))?
        .query_row([id], |row| info_from_row(row, &projects))?)
}

fn ref_from_row(row: &Row) -> rusqlite::Result<PageRef> {
    Ok(PageRef {
        id: row.get(0)?,
        slug: row.get(1)?,
        title: row.get(2)?,
        archived: row.get(3)?,
    })
}

/// A page as the functions here work on it.
struct Current {
    id: String,
    slug: String,
    version: i64,
    title: String,
    body: String,
    place: Place,
    parent_id: Option<String>,
    position: Option<i64>,
    archive_root: Option<String>,
    /// The id of its project.
    project: String,
    /// Whether that is archived, and the page with it.
    project_archived: bool,
}

/// The page of this workspace with that id, slug or former slug.
fn find(connection: &Connection, access: &Access, reference: &str) -> Result<Current> {
    connection
        .prepare_cached(
            "SELECT p.id, p.slug, p.version, v.title, v.body, p.place, p.parent_id, p.position,
                    p.archive_root, p.project_id, pr.archived_at IS NOT NULL
             FROM page_names n
             JOIN pages p ON p.id = n.page_id JOIN projects pr ON pr.id = p.project_id
             JOIN page_versions v ON v.page_id = p.id AND v.number = p.version
             WHERE n.project_id = ?1 AND n.name = ?2",
        )?
        .query_row(
            (access.workspace_id(), reference.nfc().to_string()),
            |row| {
                Ok(Current {
                    id: row.get(0)?,
                    slug: row.get(1)?,
                    version: row.get(2)?,
                    title: row.get(3)?,
                    body: row.get(4)?,
                    place: row.get(5)?,
                    parent_id: row.get(6)?,
                    position: row.get(7)?,
                    archive_root: row.get(8)?,
                    project: row.get(9)?,
                    project_archived: row.get(10)?,
                })
            },
        )
        .optional()?
        .ok_or(Error::NotFound("page"))
}

/// The same page, for a module that links to it.
pub(super) fn find_ref(
    connection: &Connection,
    access: &Access,
    reference: &str,
) -> Result<PageRef> {
    let page = find(connection, access, reference)?;
    let archived = page.is_archived();
    Ok(PageRef {
        id: page.id,
        slug: page.slug,
        title: page.title,
        archived,
    })
}

/// Refuses an archived page, for a module that adds something to it.
pub(super) fn must_be_active(
    connection: &Connection,
    access: &Access,
    page: &PageRef,
) -> Result<()> {
    match page.archived {
        true => find(connection, access, &page.id)?.must_be_active(connection, access),
        false => Ok(()),
    }
}

impl Current {
    fn is_archived(&self) -> bool {
        self.project_archived || self.archive_root.is_some()
    }

    fn must_be_active(&self, connection: &Connection, access: &Access) -> Result<()> {
        if self.project_archived {
            let project = Projects::of(connection, access)?.find(&self.project)?;
            return Err(projects::Refusal::Archived(project.slug).into());
        }
        match self.archive_root {
            None => Ok(()),
            Some(_) => Err(Error::Conflict(
                "this page is archived: unarchive it first".into(),
            )),
        }
    }

    /// For an edit made on version `base`.
    fn must_be_at(&self, connection: &Connection, access: &Access, base: i64) -> Result<()> {
        self.must_be_active(connection, access)?;
        if base == self.version {
            return Ok(());
        }
        Err(Error::Stale {
            base,
            current: self.version,
        })
    }
}

struct Draft {
    title: String,
    body: String,
    summary: Option<String>,
    restored_from: Option<i64>,
}

fn check_title(title: &str) -> Result<String> {
    check_text("title", title, 200)
}

/// A summary is optional, so a blank one is none.
pub(super) fn check_summary(summary: Option<&str>) -> Result<Option<String>> {
    summary
        .filter(|summary| !summary.trim().is_empty())
        .map(|summary| check_text("summary", summary, 200))
        .transpose()
}

/// Lines end in `\n`, and nothing is left of a terminal's codes, in everything that is stored or compared.
pub(super) fn unix_lines(text: &str) -> String {
    clean_text(text).replace("\r\n", "\n")
}

/// Saves a version, and what follows from a page's text: its links, the cards it mentions and its search
/// entry. The page's row must exist, and still say the version before, whose text is `before`.
fn save(
    tx: &WriteTx,
    access: &Access,
    (id, slug): (&str, &str),
    number: i64,
    before: &str,
    draft: &Draft,
) -> Result<()> {
    if draft.body.len() > MAX_BODY {
        let message = format!("a page holds at most {} KB", MAX_BODY / 1024);
        return Err(Error::invalid("body", message));
    }
    let links = text::links(&draft.body);
    if links.len() > MAX_LINKS {
        let message = format!("a page links to at most {MAX_LINKS} others");
        return Err(Error::invalid("body", message));
    }
    tx.execute(
        "INSERT INTO page_versions (page_id, number, title, size, summary, restored_from,
                                    author_kind, author_id, created_at, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        (
            id,
            number,
            &draft.title,
            draft.body.chars().count() as i64,
            &draft.summary,
            draft.restored_from,
            access.actor.kind(),
            access.actor.id(),
            Timestamp::now(),
            &draft.body,
        ),
    )?;
    tx.execute("UPDATE pages SET version = ?2 WHERE id = ?1", (id, number))?;
    tx.execute("DELETE FROM page_links WHERE source_id = ?1", [id])?;
    tx.execute(
        "INSERT INTO page_links (source_id, target) SELECT ?1, value FROM json_each(?2)",
        (id, json!(links).to_string()),
    )?;
    let title = draft.title.as_str();
    let source = Source {
        kind: "page",
        id,
        place: Where::Page { id, slug, title },
    };
    mentions::write(tx, access, &source, before, &draft.body)?;
    index(tx, access, id, &draft.title, &draft.body)
}

fn index(tx: &WriteTx, access: &Access, id: &str, title: &str, body: &str) -> Result<()> {
    tx.index(
        access,
        Entry {
            kind: "page",
            subject_id: id,
            title,
            body,
        },
    )
}

pub(super) fn record(
    tx: &WriteTx,
    access: &Access,
    id: &str,
    verb: &str,
    payload: serde_json::Value,
) -> Result<()> {
    tx.record(
        access,
        NewEvent {
            verb,
            subject_type: "page",
            subject_id: id,
            payload,
        },
    )?;
    Ok(())
}

fn write_labels(tx: &WriteTx, id: &str, labels: &[String]) -> Result<()> {
    tx.execute("DELETE FROM page_labels WHERE page_id = ?1", [id])?;
    tx.execute(
        "INSERT INTO page_labels (page_id, label) SELECT ?1, value FROM json_each(?2)",
        (id, json!(labels).to_string()),
    )?;
    Ok(())
}

pub(super) fn check_slug(slug: &str) -> Result<()> {
    if !slug.is_empty() && slugify(slug) == slug {
        return Ok(());
    }
    Err(Error::invalid(
        "slug",
        "use 1 to 64 lowercase letters of any script, without accents on Latin ones, and digits, with \
         single hyphens between words",
    ))
}

/// Whose name this is, if any page of the workspace has or had it.
fn name_owner(tx: &WriteTx, access: &Access, name: &str) -> Result<Option<String>> {
    Ok(tx
        .prepare_cached("SELECT page_id FROM page_names WHERE project_id = ?1 AND name = ?2")?
        .query_row((access.workspace_id(), name), |row| row.get(0))
        .optional()?)
}

fn add_name(tx: &WriteTx, access: &Access, id: &str, name: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO page_names (project_id, name, page_id) VALUES (?1, ?2, ?3)",
        (access.workspace_id(), name, id),
    )?;
    Ok(())
}

fn slug_taken() -> Error {
    Error::Conflict("this slug is, or was, another page's".into())
}

/// A free slug made from the title, numbered if need be. One that a page of another project has gets the slug of this
/// `project` too.
fn slug_from(tx: &WriteTx, access: &Access, project: &ProjectRef, title: &str) -> Result<String> {
    let mut base = slugify(title);
    if base.is_empty() {
        base.push_str("page");
    }
    let with = |base: &str, suffix: String| {
        let start: String = base.chars().take(64 - suffix.len()).collect();
        format!("{}{suffix}", start.trim_end_matches('-'))
    };
    if let Some(owner) = name_owner(tx, access, &base)?
        && find(tx, access, &owner)?.project != project.id
    {
        // A slug of a project may have what one of a page has not.
        base = with(&base, format!("-{}", slugify(&project.slug)));
    }
    let mut slug = base.clone();
    let mut n = 2;
    while name_owner(tx, access, &slug)?.is_some() {
        slug = with(&base, format!("-{n}"));
        n += 1;
    }
    Ok(slug)
}

pub fn create(app: &App, actor: &Actor, slug: &str, new: NewPage) -> Result<PageInfo> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let draft = Draft {
            title: check_title(&new.title)?,
            body: unix_lines(&new.body),
            summary: None,
            restored_from: None,
        };
        let labels = check_labels(&new.labels)?;
        let projects = Projects::of(tx, access)?;
        let project = match &new.parent {
            // That it may go there is checked below, once there is a page.
            Some(parent) => {
                let project = new.project.as_deref();
                tree::project_of_parent(tx, access, &projects, project, parent)?
            }
            None => projects.for_new(new.project.as_deref())?,
        };
        let page_slug = match new.slug {
            None => slug_from(tx, access, &project, &draft.title)?,
            Some(slug) => {
                check_slug(&slug)?;
                if name_owner(tx, access, &slug)?.is_some() {
                    return Err(slug_taken());
                }
                slug
            }
        };
        let id = new_id();
        // Loose until it is put where it goes.
        tx.execute(
            "INSERT INTO pages (id, project_id, slug, version, place) VALUES (?1, ?2, ?3, 1, 'loose')",
            (&id, &project.id, &page_slug),
        )?;
        add_name(tx, access, &id, &id)?;
        add_name(tx, access, &id, &page_slug)?;
        save(tx, access, (&id, &page_slug), 1, "", &draft)?;
        write_labels(tx, &id, &labels)?;
        let to = Move {
            place: new.place,
            project: Some(project.id),
            parent: new.parent,
            position: new.position,
        };
        let target = tree::Target::check(tx, access, &id, &to)?;
        target.put(tx, &id, to.position)?;
        let payload = json!({
            "title": draft.title, "slug": page_slug,
            "place": new.place, "parent": target.parent,
        });
        record(tx, access, &id, "created", payload)?;
        let info = info(tx, access, &id)?;
        if let Some(card) = &new.card {
            pages::link_new(tx, access, card, &(&info).into())?;
        }
        Ok(info)
    })
}

pub fn get(app: &App, actor: &Actor, slug: &str, page: &str, view: View) -> Result<PageView> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let page = find(connection, access, page)?;
        let content = match view {
            View::Full => Content::Body(page.body),
            View::Outline => Content::Outline(text::outline(&page.body)),
            View::Section(reference) => {
                let (heading, body) = text::section(&page.body, &reference)?;
                Content::Section(Section { heading, body })
            }
        };
        Ok(PageView {
            info: info(connection, access, &page.id)?,
            cards: pages::cards_of(connection, &page.id)?,
            mentions: mentions::by_page(connection, &page.id)?,
            attachments: attachments::of_page(connection, &page.id)?,
            content,
        })
    })
}

/// Latest change first.
pub fn list(
    app: &App,
    actor: &Actor,
    slug: &str,
    filter: &Filter,
    page: &PageRequest,
) -> Result<Page<PageInfo>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let (after, after_id) = page.after::<(i64, String)>()?.unzip();
        let projects = Projects::of(connection, access)?;
        let rows = query_all(
            connection,
            &format!("{INFO} WHERE p.id IN ({LATEST}) ORDER BY now.created_at DESC, p.id DESC"),
            (
                projects.filter(filter.project.as_deref())?,
                after,
                after_id,
                filter.place,
                filter.label.as_ref().map(|label| label.to_lowercase()),
                filter.archived,
                page.fetch(),
            ),
            |row| info_from_row(row, &projects),
        )?;
        Ok(Page::build(rows, page, |info| {
            (info.updated_at.0, info.id.clone())
        }))
    })
}

/// Saves a new version. An edit that changes nothing saves and records nothing.
pub fn edit(app: &App, actor: &Actor, slug: &str, page: &str, edit: Edit) -> Result<PageInfo> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let page = find(tx, access, page)?;
        page.must_be_at(tx, access, edit.base_version)?;
        let title = match &edit.title {
            Some(title) => check_title(title)?,
            None => page.title.clone(),
        };
        let body = match (&edit.body, &edit.append, &edit.replace, &edit.section) {
            (None, None, None, None) if edit.title.is_some() => page.body.clone(),
            (Some(body), None, None, None) => unix_lines(body),
            (None, Some(text), None, None) => text::append(&page.body, &unix_lines(text)),
            (None, None, Some(Replace { old, new }), None) => {
                text::replace(&page.body, &unix_lines(old), &unix_lines(new))?
            }
            (None, None, None, Some(NewSection { heading, body })) => {
                text::replace_section(&page.body, heading, &unix_lines(body))?
            }
            _ => {
                return Err(Error::BadRequest(
                    "give a title, or one of body, append, replace and section, or a title and one of them".into(),
                ));
            }
        };
        let draft = Draft {
            title,
            body,
            summary: check_summary(edit.summary.as_deref())?,
            restored_from: None,
        };
        if (&draft.title, &draft.body) != (&page.title, &page.body) {
            let version = page.version + 1;
            let names = (&*page.id, &*page.slug);
            save(tx, access, names, version, &page.body, &draft)?;
            let mut payload = json!({
                "title": draft.title, "slug": page.slug,
                "version": version, "summary": draft.summary,
            });
            if draft.title != page.title {
                payload["previous_title"] = page.title.into();
            }
            record(tx, access, &page.id, "edited", payload)?;
        }
        info(tx, access, &page.id)
    })
}

/// Changes the slug. The old one keeps opening the page, and the page may take it back.
pub fn rename(app: &App, actor: &Actor, slug: &str, page: &str, to: &str) -> Result<PageInfo> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let page = find(tx, access, page)?;
        page.must_be_active(tx, access)?;
        check_slug(to)?;
        if to != page.slug {
            match name_owner(tx, access, to)? {
                None => add_name(tx, access, &page.id, to)?,
                // Its own id is a name of the page too, but not one to show.
                Some(owner) if owner == page.id && to != page.id => {}
                Some(_) => return Err(slug_taken()),
            }
            tx.execute("UPDATE pages SET slug = ?2 WHERE id = ?1", (&page.id, to))?;
            let payload = json!({ "title": page.title, "from": page.slug, "to": to });
            record(tx, access, &page.id, "renamed", payload)?;
        }
        info(tx, access, &page.id)
    })
}

/// Replaces the labels.
pub fn set_labels(
    app: &App,
    actor: &Actor,
    slug: &str,
    page: &str,
    labels: &[String],
) -> Result<PageInfo> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let page = find(tx, access, page)?;
        page.must_be_active(tx, access)?;
        let labels = check_labels(labels)?;
        let before = info(tx, access, &page.id)?;
        if labels == before.labels {
            return Ok(before);
        }
        write_labels(tx, &page.id, &labels)?;
        let payload = json!({ "title": page.title, "from": before.labels, "to": labels });
        record(tx, access, &page.id, "labeled", payload)?;
        Ok(PageInfo { labels, ..before })
    })
}

/// The pages that link to this one, by title. Archived ones do not count.
pub fn backlinks(
    app: &App,
    actor: &Actor,
    slug: &str,
    page: &str,
    request: &PageRequest,
) -> Result<Page<PageRef>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let page = find(connection, access, page)?;
        let (after, after_id) = request.after::<(String, String)>()?.unzip();
        let by_title = json!(names_by_title(connection, access, &page.id)?).to_string();
        let rows = query_all(
            connection,
            BACKLINKS,
            (
                access.workspace_id(),
                &page.id,
                after,
                after_id,
                request.fetch(),
                by_title,
            ),
            ref_from_row,
        )?;
        Ok(Page::build(rows, request, |page| {
            (page.title.clone(), page.id.clone())
        }))
    })
}

/// Every title that a page has or had.
fn titles(connection: &Connection, id: &str) -> Result<Vec<String>> {
    query_all(
        connection,
        "SELECT DISTINCT title FROM page_versions WHERE page_id = ?1",
        [id],
        |row| row.get(0),
    )
}

/// The other half of `linked_pages`: what a link by one of the page's titles is called, where only the slug of
/// version 1.1 leads here and no page has the whole name.
fn names_by_title(connection: &Connection, access: &Access, id: &str) -> Result<Vec<String>> {
    let mut owner = connection
        .prepare_cached("SELECT page_id FROM page_names WHERE project_id = ?1 AND name = ?2")?;
    let mut owned_by = |name: &str| -> Result<Option<String>> {
        Ok(owner
            .query_row((access.workspace_id(), name), |row| row.get(0))
            .optional()?)
    };
    let mut names = Vec::new();
    for title in titles(connection, id)? {
        let Some(former) = text::former_slug(&title) else {
            continue;
        };
        let name = slugify(&title);
        if owned_by(&former)?.as_deref() == Some(id) && owned_by(&name)?.is_none() {
            names.push(name);
        }
    }
    Ok(names)
}

/// The project that a page is in now.
pub fn project_of(app: &App, actor: &Actor, slug: &str, page: &str) -> Result<ProjectRef> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let page = find(connection, access, page)?;
        Projects::of(connection, access)?.find(&page.project)
    })
}

/// The pages that a text's `[[links]]` open, by the slug of what each says. A name without a page is not there.
///
/// Pages from version 1.1 may have a slug with only the Latin letters of their title. A link with that title
/// still opens them, as long as no page has the whole name.
pub fn linked_pages(
    app: &App,
    actor: &Actor,
    slug: &str,
    body: &str,
) -> Result<HashMap<String, PageRef>> {
    let names = text::links_as_written(body);
    // Most texts have none, and a page has as many texts as comments.
    if names.is_empty() {
        return Ok(HashMap::new());
    }
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let find = |names: Vec<&str>| -> Result<HashMap<String, PageRef>> {
            let names = json!(names).to_string();
            let rows = query_all(connection, LINKED, (access.workspace_id(), names), |row| {
                Ok((row.get(4)?, ref_from_row(row)?))
            })?;
            Ok(rows.into_iter().collect())
        };
        let mut pages = find(names.keys().map(String::as_str).collect())?;
        let former: Vec<(&String, String)> = names
            .iter()
            .filter(|(name, _)| !pages.contains_key(*name))
            .filter_map(|(name, written)| Some((name, text::former_slug(written)?)))
            .collect();
        if former.is_empty() {
            return Ok(pages);
        }
        let found = find(former.iter().map(|(_, former)| former.as_str()).collect())?;
        for (name, former) in &former {
            if let Some(page) = found.get(former)
                && titles(connection, &page.id)?
                    .iter()
                    .any(|title| slugify(title) == **name)
            {
                pages.insert((*name).clone(), page.clone());
            }
        }
        Ok(pages)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::plan_of;

    #[test]
    fn links_are_followed_from_their_names() {
        let linked = plan_of(LINKED);
        assert!(
            linked.contains("SEARCH n USING PRIMARY KEY (project_id=? AND name=?)"),
            "{linked}"
        );
        let back = plan_of(BACKLINKS);
        assert!(
            back.contains("SEARCH p USING INDEX sqlite_autoindex_pages_1 (id=?)"),
            "{back}"
        );
        assert_eq!(
            back.matches("page_links_by_target (target=?)").count(),
            2,
            "{back}"
        );
    }

    #[test]
    fn a_listing_finds_its_pages_before_it_describes_them() {
        let plan = plan_of(&format!(
            "{INFO} WHERE p.id IN ({LATEST}) ORDER BY now.created_at DESC, p.id DESC"
        ));
        assert!(
            plan.contains("SEARCH p USING INDEX sqlite_autoindex_pages_1 (id=?)"),
            "{plan}"
        );
    }
}
