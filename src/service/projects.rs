//! Projects: what a workspace's boards, wiki, canvases and card prefixes are sorted into.
//!
//! - They are organisation, not permission: whoever is in the workspace reads all of them, and does in each what their role
//!   allows. Projects themselves are changed by whoever may change boards (`boards::may_manage`).
//! - Boards, pages and canvases say which project they are of. A card is of its board's, a frame of its canvas's, a comment
//!   or a file of what it is on, and an event of what it is about, as that is now. Keys, slugs and links are the whole workspace's.
//! - An archived project is one date. What is archived because of it is found by `board_archived_at!`, `page_archived_at!`,
//!   `canvas_archived_at!` and `frame_archived_at!`, which every query that asks whether one of them is goes through.
//! - Nothing here guesses: whoever puts something in a workspace with several projects says which, or is told which there are.

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::access::{Access, Actor, Role};
use super::board::boards;
use super::events::NewEvent;
use super::wiki::text::slugify;
use super::workspaces::Workspace;
use super::{check_handle, check_text, new_id, query_all};
use crate::db::WriteTx;
use crate::time::Timestamp;
use crate::{App, Error, Result};

pub const NAME_MAX: usize = 60;
/// All of them are read by whatever names one.
pub const MOST: usize = 200;

/// When a board, `bo` in the query, was archived: itself, or its project.
macro_rules! board_archived_at {
    () => {
        "coalesce(bo.archived_at, (SELECT archived_at FROM projects WHERE id = bo.project_id))"
    };
}
/// The same of a page, `p` in the query.
macro_rules! page_archived_at {
    () => {
        "coalesce(p.archived_at, (SELECT archived_at FROM projects WHERE id = p.project_id))"
    };
}
/// The same of a canvas, `cv` in the query.
macro_rules! canvas_archived_at {
    () => {
        "coalesce(cv.archived_at, (SELECT archived_at FROM projects WHERE id = cv.project_id))"
    };
}
/// The same of a frame, `fr` in the query, on its canvas `cv`.
macro_rules! frame_archived_at {
    () => {
        "coalesce(fr.archived_at, cv.archived_at, (SELECT archived_at FROM projects WHERE id = cv.project_id))"
    };
}
pub(super) use {board_archived_at, canvas_archived_at, frame_archived_at, page_archived_at};

/// The project of the card with an id.
macro_rules! project_of_card {
    ($id:literal) => {
        concat!(
            "(SELECT pb.project_id FROM cards pc JOIN board_columns pl ON pl.id = pc.column_id
              JOIN boards pb ON pb.id = pl.board_id WHERE pc.id = ",
            $id,
            ")"
        )
    };
}
pub(super) use project_of_card;

/// Which project something is of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectRef {
    pub id: String,
    pub slug: String,
    pub name: String,
    /// The workspace has no other: whoever is short of room need not say it.
    #[serde(skip)]
    pub alone: bool,
    #[serde(skip)]
    pub archived: bool,
}

impl ProjectRef {
    /// Its slug, if there are others.
    pub fn told(&self) -> Option<&str> {
        (!self.alone).then_some(self.slug.as_str())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Project {
    pub id: String,
    /// Unique in the workspace. Any call that takes a project takes this or its id.
    pub slug: String,
    pub name: String,
    /// Of the keys of its new cards.
    pub card_prefix: String,
    /// Set while it is archived, and its boards, pages and canvases with it.
    pub archived_at: Option<Timestamp>,
    pub created_at: Timestamp,
}

/// A board, for who has to choose one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BoardChoice {
    pub id: String,
    pub name: String,
    /// The slug of its project.
    pub project: String,
}

/// Why something is not done, with what there is to choose from. Typed, so that each surface can say in its own words
/// what to do about it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// `boards` is empty where no board can be given instead.
    #[error(
        "this workspace has several projects: give `project`, one of {}{}",
        slugs(projects),
        instead(boards)
    )]
    WhichProject {
        projects: Vec<ProjectRef>,
        boards: Vec<BoardChoice>,
    },
    #[error("several boards have this name: give the id of one, {}", listed(.0))]
    WhichBoard(Vec<BoardChoice>),
    /// What was given is of another project than the one that was given with it.
    #[error("this {what} is of the project {project}, and not of the one given")]
    Elsewhere { what: &'static str, project: String },
    #[error("a project of this workspace has this slug")]
    SlugTaken,
    /// By the project with this slug, now or for cards that it made.
    #[error("the prefix {prefix} is of the project {project}, which made cards with it or will")]
    PrefixTaken { prefix: String, project: String },
    #[error("a workspace needs a project, and this is the only one that is not archived")]
    OnlyProject,
    #[error(
        "the project {0} needs a board, and this is the only one that is not archived: make another board there first"
    )]
    OnlyBoard(String),
    /// The keys of the cards.
    #[error("agents are working on {}", .0.join(", "))]
    CardsClaimed(Vec<String>),
    /// With its slug.
    #[error("the project {0} is archived: restore it first")]
    Archived(String),
    #[error("a workspace can have at most {MOST} projects")]
    TooMany,
}

fn slugs(projects: &[ProjectRef]) -> String {
    let slugs: Vec<&str> = projects.iter().map(|one| one.slug.as_str()).collect();
    slugs.join(", ")
}

fn listed(boards: &[BoardChoice]) -> String {
    let boards: Vec<String> = boards
        .iter()
        .map(|board| format!("{} ({} of {})", board.id, board.name, board.project))
        .collect();
    boards.join(", ")
}

fn instead(boards: &[BoardChoice]) -> String {
    if boards.is_empty() {
        return String::new();
    }
    format!(". Or give `board`, the id of one: {}", listed(boards))
}

impl Refusal {
    /// For `Error::reason`, and for programs that ask the API: which one it is.
    pub fn name(&self) -> &'static str {
        match self {
            Self::WhichProject { .. } => "which_project",
            Self::WhichBoard(_) => "which_board",
            Self::Elsewhere { .. } => "of_another_project",
            Self::SlugTaken => "project_slug_taken",
            Self::PrefixTaken { .. } => "card_prefix_taken",
            Self::OnlyProject => "only_project",
            Self::OnlyBoard(_) => "only_board",
            Self::CardsClaimed(_) => "cards_claimed",
            Self::Archived(_) => "project_archived",
            Self::TooMany => "too_many_projects",
        }
    }

    /// The field that has to be given, or given another way. None if what was asked for is understood, and refused.
    pub fn field(&self) -> Option<&'static str> {
        match self {
            Self::WhichProject { .. } => Some("project"),
            Self::WhichBoard(_) => Some("board"),
            Self::Elsewhere { what, .. } => Some(what),
            _ => None,
        }
    }
}

/// All projects of a workspace, in their order, called as they are now.
pub(super) struct Projects {
    all: Vec<Project>,
}

impl Projects {
    pub fn of(connection: &Connection, access: &Access) -> Result<Self> {
        let Workspace { name, slug, .. } = &access.workspace;
        let all = query_all(
            connection,
            "SELECT pr.id, coalesce(pr.slug, ?1), coalesce(pr.name, ?2), s.card_prefix, pr.archived_at, pr.created_at
             FROM projects pr JOIN board_settings s ON s.project_id = pr.id ORDER BY pr.position",
            (slug, name),
            |row| {
                Ok(Project {
                    id: row.get(0)?,
                    slug: row.get(1)?,
                    name: row.get(2)?,
                    card_prefix: row.get(3)?,
                    archived_at: row.get(4)?,
                    created_at: row.get(5)?,
                })
            },
        )?;
        Ok(Self { all })
    }

    pub fn alone(&self) -> bool {
        self.all.len() == 1
    }

    fn reference(&self, project: &Project) -> ProjectRef {
        ProjectRef {
            id: project.id.clone(),
            slug: project.slug.clone(),
            name: project.name.clone(),
            alone: self.alone(),
            archived: project.archived_at.is_some(),
        }
    }

    /// What the project of a row is called.
    pub fn named(&self, id: &str) -> Option<ProjectRef> {
        let found = self.all.iter().find(|project| project.id == id)?;
        Some(self.reference(found))
    }

    /// `named`, of a row that has to have one, inside of a query.
    pub fn of_row(&self, id: &str) -> rusqlite::Result<ProjectRef> {
        self.named(id).ok_or(rusqlite::Error::QueryReturnedNoRows)
    }

    /// By its id or slug, archived or not.
    pub fn find(&self, reference: &str) -> Result<ProjectRef> {
        let mut all = self.all.iter();
        let found = all.find(|project| project.id == reference || project.slug == reference);
        let found = found.ok_or(Error::NotFound("project"))?;
        Ok(self.reference(found))
    }

    /// The id for a filter.
    pub fn filter(&self, reference: Option<&str>) -> Result<Option<String>> {
        reference
            .map(|reference| self.find(reference).map(|project| project.id))
            .transpose()
    }

    /// Those that are not archived.
    fn open(&self) -> impl Iterator<Item = &Project> {
        self.all
            .iter()
            .filter(|project| project.archived_at.is_none())
    }

    /// Where something new goes: the project that is asked for, or the only one that takes it. `boards` are what could
    /// be given instead.
    pub fn to_put_in(
        &self,
        asked: Option<&str>,
        boards: impl FnOnce() -> Result<Vec<BoardChoice>>,
    ) -> Result<ProjectRef> {
        if let Some(asked) = asked {
            let project = self.find(asked)?;
            return match project.archived {
                true => Err(Refusal::Archived(project.slug).into()),
                false => Ok(project),
            };
        }
        let mut open = self.open();
        match (open.next(), open.next()) {
            (Some(only), None) => Ok(self.reference(only)),
            _ => Err(Refusal::WhichProject {
                projects: self.open().map(|one| self.reference(one)).collect(),
                boards: boards()?,
            }
            .into()),
        }
    }

    /// `to_put_in`, where a board cannot be given instead.
    pub fn for_new(&self, asked: Option<&str>) -> Result<ProjectRef> {
        self.to_put_in(asked, || Ok(Vec::new()))
    }

    fn whole(&self, reference: &str) -> Result<Project> {
        let id = self.find(reference)?.id;
        let found = self.all.iter().find(|project| project.id == id);
        Ok(found.expect("it was just found").clone())
    }
}

/// All of them, or the archived ones only, in the order in which they were made.
pub fn list(app: &App, actor: &Actor, slug: &str, archived: bool) -> Result<Vec<Project>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let mut all = Projects::of(connection, access)?.all;
        all.retain(|project| project.archived_at.is_some() == archived);
        Ok(all)
    })
}

/// All of them, archived or not, for what only has to name them or lead to them. One that is archived may still be read.
pub fn references(app: &App, actor: &Actor, slug: &str) -> Result<Vec<ProjectRef>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let projects = Projects::of(connection, access)?;
        let all = projects.all.iter();
        Ok(all.map(|project| projects.reference(project)).collect())
    })
}

pub fn get(app: &App, actor: &Actor, slug: &str, project: &str) -> Result<Project> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        Projects::of(connection, access)?.whole(project)
    })
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewProject {
    pub name: String,
    /// Made from the name if missing.
    pub slug: Option<String>,
    /// Of its cards' keys. Made from the slug if missing.
    pub card_prefix: Option<String>,
}

/// Creates a project with one board, as a new workspace has.
pub fn create(app: &App, actor: &Actor, slug: &str, new: NewProject) -> Result<Project> {
    boards::change_layout(app, actor, slug, |tx, access| {
        let projects = Projects::of(tx, access)?;
        if projects.all.len() >= MOST {
            return Err(Refusal::TooMany.into());
        }
        let name = check_text("name", &new.name, NAME_MAX)?;
        let slug = match new.slug {
            Some(slug) => check_slug(&projects, slug)?,
            None => slug_from(&projects, &name),
        };
        let prefix = match new.card_prefix {
            Some(prefix) => boards::check_prefix("card_prefix", &prefix)?,
            None => free_prefix(tx, &slug)?,
        };
        let (id, now) = (new_id(), Timestamp::now());
        tx.execute(
            "INSERT INTO projects (id, name, slug, position, created_at)
             SELECT ?1, ?2, ?3, coalesce(max(position), 0) + 1, ?4 FROM projects",
            (&id, &name, &slug, now),
        )?;
        take_prefix(tx, access, &id, &prefix)?;
        boards::begin_project(tx, &id, &prefix, access.workspace.language, now)?;
        let payload = json!({ "name": name, "slug": slug, "card_prefix": prefix });
        record(tx, access, &id, "created", payload)?;
        Projects::of(tx, access)?.whole(&id)
    })
}

/// The first project of a new workspace, which is called what the workspace is.
pub(super) fn begin(tx: &Connection, workspace: &Workspace) -> Result<()> {
    let prefix = first_prefix(&workspace.slug, 3);
    let (id, now) = (&workspace.id, workspace.created_at);
    tx.execute(
        "INSERT INTO projects (id, position, created_at) VALUES (?1, 1, ?2)",
        (id, now),
    )?;
    tx.execute(
        "INSERT INTO card_prefixes (prefix, project_id) VALUES (?1, ?2)",
        (&prefix, id),
    )?;
    boards::begin_project(tx, id, &prefix, workspace.language, now)
}

/// The same for a file that a 1.x's rows were just put in: what the migration does for one that has them.
pub(crate) fn begin_with_what_is_there(tx: &Connection, workspace_id: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO projects (id, position, created_at)
         VALUES (?1, 1, coalesce((SELECT min(created_at) FROM boards), 0))",
        [workspace_id],
    )?;
    tx.execute(
        "INSERT INTO card_prefixes (prefix, project_id)
         SELECT card_prefix, ?1 FROM board_settings
         UNION SELECT substr(key, 1, instr(key, '-') - 1), ?1 FROM cards",
        [workspace_id],
    )?;
    Ok(())
}

/// What to change; None leaves it as it is. Archiving and restoring go alone.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectPatch {
    pub name: Option<String>,
    /// The one before is free at once, and finds nothing any more.
    pub slug: Option<String>,
    pub archived: Option<bool>,
}

pub fn update(
    app: &App,
    actor: &Actor,
    slug: &str,
    project: &str,
    patch: ProjectPatch,
) -> Result<Project> {
    boards::change_layout(app, actor, slug, |tx, access| {
        let projects = Projects::of(tx, access)?;
        let project = projects.whole(project)?;
        match patch {
            ProjectPatch {
                name: None,
                slug: None,
                archived: Some(archived),
            } => set_archived(tx, access, &projects, &project, archived)?,
            ProjectPatch {
                name,
                slug,
                archived: None,
            } if name.is_some() || slug.is_some() => {
                if project.archived_at.is_some() {
                    return Err(Refusal::Archived(project.slug).into());
                }
                rename(tx, access, &projects, &project, name, slug)?;
            }
            _ => {
                return Err(Error::BadRequest(
                    "give name, slug or both, or archived alone".into(),
                ));
            }
        }
        Projects::of(tx, access)?.whole(&project.id)
    })
}

fn rename(
    tx: &WriteTx,
    access: &Access,
    projects: &Projects,
    project: &Project,
    name: Option<String>,
    slug: Option<String>,
) -> Result<()> {
    let name = match name {
        Some(name) => check_text("name", &name, NAME_MAX)?,
        None => project.name.clone(),
    };
    let slug = match slug {
        Some(slug) if slug != project.slug => check_slug(projects, slug)?,
        _ => project.slug.clone(),
    };
    if name != project.name {
        tx.execute(
            "UPDATE projects SET name = ?1 WHERE id = ?2",
            (&name, &project.id),
        )?;
    }
    if slug != project.slug {
        tx.execute(
            "UPDATE projects SET slug = ?1 WHERE id = ?2",
            (&slug, &project.id),
        )?;
    }
    if name != project.name {
        let payload = json!({ "from": project.name, "name": name });
        record(tx, access, &project.id, "renamed", payload)?;
    }
    if slug != project.slug {
        let payload = json!({ "name": name, "from": project.slug, "to": slug });
        record(tx, access, &project.id, "slug_changed", payload)?;
    }
    Ok(())
}

fn set_archived(
    tx: &WriteTx,
    access: &Access,
    projects: &Projects,
    project: &Project,
    archived: bool,
) -> Result<()> {
    if archived == project.archived_at.is_some() {
        return Ok(());
    }
    let now = Timestamp::now();
    if archived {
        if projects.open().count() == 1 {
            return Err(Refusal::OnlyProject.into());
        }
        let claimed: Vec<String> = query_all(
            tx,
            "SELECT c.key FROM card_claims cl JOIN cards c ON c.id = cl.card_id
             JOIN board_columns col ON col.id = c.column_id JOIN boards bo ON bo.id = col.board_id
             WHERE bo.project_id = ?1 AND cl.expires_at > ?2 ORDER BY bo.position, col.position, c.position",
            (&project.id, now),
            |row| row.get(0),
        )?;
        if !claimed.is_empty() {
            return Err(Refusal::CardsClaimed(claimed).into());
        }
    }
    tx.execute(
        "UPDATE projects SET archived_at = ?1 WHERE id = ?2",
        (archived.then_some(now), &project.id),
    )?;
    let verb = if archived { "archived" } else { "restored" };
    record(
        tx,
        access,
        &project.id,
        verb,
        json!({ "name": project.name }),
    )
}

fn record(
    tx: &WriteTx,
    access: &Access,
    id: &str,
    verb: &str,
    payload: serde_json::Value,
) -> Result<()> {
    let event = NewEvent {
        verb,
        subject_type: "project",
        subject_id: id,
        payload,
    };
    tx.record(access, event).map(drop)
}

// ---- Slugs ----

/// `projects` has the first one's too, which its row may not say.
fn check_slug(projects: &Projects, slug: String) -> Result<String> {
    check_handle("slug", &slug)?;
    match projects.all.iter().any(|project| project.slug == slug) {
        true => Err(Refusal::SlugTaken.into()),
        false => Ok(slug),
    }
}

/// A free one made from the name, numbered if need be.
fn slug_from(projects: &Projects, name: &str) -> String {
    let slug = slugify(name);
    let parts: Vec<String> = slug
        .split('-')
        .map(|word| word.chars().filter(char::is_ascii_alphanumeric).collect())
        .filter(|word: &String| !word.is_empty())
        .collect();
    let mut base: String = parts.join("-").chars().take(28).collect();
    base.truncate(base.trim_end_matches('-').len());
    if base.is_empty() {
        base.push_str("project");
    }
    let taken = |slug: &str| projects.all.iter().any(|project| project.slug == slug);
    let numbered = (2..).map(|n| format!("{base}-{n}"));
    let mut all = std::iter::once(base.clone()).chain(numbered);
    all.find(|slug| !taken(slug))
        .expect("there is always another number")
}

// ---- Prefixes ----

/// The first letters or digits of the slug, starting with a letter: CAS for casa.
fn first_prefix(slug: &str, length: usize) -> String {
    let digit = slug.starts_with(|c: char| c.is_ascii_digit());
    let letters = slug.chars().filter(|c| c.is_ascii_alphanumeric());
    let all = digit.then_some('C').into_iter().chain(letters);
    all.take(length).collect::<String>().to_ascii_uppercase()
}

/// One that no project has: more letters of the slug, or a number after the first two.
fn free_prefix(tx: &Connection, slug: &str) -> Result<String> {
    let longer = (3..=boards::PREFIX_MAX).map(|length| first_prefix(slug, length));
    let short = first_prefix(slug, 2);
    let numbered = (2..10_000).map(|n| format!("{short}{n}"));
    for prefix in longer.chain(numbered) {
        if owner(tx, &prefix)?.is_none() {
            return Ok(prefix);
        }
    }
    Err(Error::invalid(
        "card_prefix",
        "choose one: none that is made from the slug is free",
    ))
}

/// The id of the project that a prefix is of.
fn owner(tx: &Connection, prefix: &str) -> Result<Option<String>> {
    Ok(tx
        .prepare_cached("SELECT project_id FROM card_prefixes WHERE prefix = ?1")?
        .query_row([prefix], |row| row.get(0))
        .optional()?)
}

/// Makes the prefix this project's for good, unless it is another's.
pub(super) fn take_prefix(
    tx: &WriteTx,
    access: &Access,
    project: &str,
    prefix: &str,
) -> Result<()> {
    match owner(tx, prefix)? {
        Some(owner) if owner == project => Ok(()),
        Some(owner) => {
            let owner = Projects::of(tx, access)?.named(&owner);
            Err(Refusal::PrefixTaken {
                prefix: prefix.to_owned(),
                project: owner.map(|project| project.slug).unwrap_or_default(),
            }
            .into())
        }
        None => {
            tx.execute(
                "INSERT INTO card_prefixes (prefix, project_id) VALUES (?1, ?2)",
                (prefix, project),
            )?;
            Ok(())
        }
    }
}

/// Lets go of a prefix that a project no longer uses, if there never was a card with it. Cards are not deleted, and keep
/// their keys.
pub(super) fn leave_prefix(tx: &WriteTx, access: &Access, prefix: &str) -> Result<()> {
    // `.` comes after `-`, so this is every key that starts with the prefix, by the index of the keys.
    tx.execute(
        "DELETE FROM card_prefixes WHERE prefix = ?1 AND NOT EXISTS (
             SELECT 1 FROM cards WHERE project_id = ?2 AND key > ?1 || '-' AND key < ?1 || '.')",
        (prefix, access.workspace_id()),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_workspace_gets_a_prefix_from_its_slug() {
        for (slug, prefix) in [
            ("casa", "CAS"),
            ("7-a", "C7A"),
            ("a_b-c", "ABC"),
            ("x", "X"),
            ("1", "C1"),
        ] {
            assert_eq!(first_prefix(slug, 3), prefix);
        }
    }
}
