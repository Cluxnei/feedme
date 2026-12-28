//! Where pages are: the tree, moves, and archiving.
//!
//! A page that is not archived has only such pages above it, all in the tree. Every function here
//! keeps that true.

use std::collections::HashMap;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Current, PageInfo, PageRef, Place, find, index, info, record, ref_from_row};
use crate::db::WriteTx;
use crate::service::access::{Access, Actor, Role};
use crate::service::attachments;
use crate::service::projects::{self, ProjectRef, Projects, page_archived_at};
use crate::service::query_all;
use crate::time::Timestamp;
use crate::{App, Error, Result};

/// Levels in the tree. The tree is walked by recursion, so there must be a limit.
const MAX_DEPTH: i64 = 12;

/// The most that is archived at once, in pages and the files on them, and in characters: all of it leaves the
/// search index in one write, and comes back in one.
const MAX_ARCHIVED: (i64, i64) = (500, 5_000_000);

#[derive(Debug, Serialize)]
pub struct TreeNode {
    /// A slug says as much to an agent, for fewer tokens.
    #[serde(skip)]
    pub id: String,
    pub slug: String,
    pub title: String,
    /// The slug of its project: at the top, if the workspace has several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<TreeNode>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    pub place: Place,
    /// To the top of this project's tree, by id or slug. None is the parent's, or the one that it is in.
    pub project: Option<String>,
    /// None is the top of the tree.
    pub parent: Option<String>,
    /// Among the siblings, from 0. None is last, or no change under the same parent.
    pub position: Option<usize>,
}

/// Which pages are in a tree: `?1` is the id of a project, or null for all.
const IN_TREE: &str = concat!(
    "(?1 IS NULL OR p.project_id = ?1) AND p.place = 'wiki' AND ",
    page_archived_at!(),
    " IS NULL"
);

/// How many pages the tree has, and the first of those at its top, for who does not need it whole: of one project, or of
/// all, one after the other.
pub fn top(
    app: &App,
    actor: &Actor,
    slug: &str,
    project: Option<&str>,
    limit: usize,
) -> Result<(i64, Vec<PageRef>)> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let project = Projects::of(connection, access)?.filter(project)?;
        let count = connection.query_row(
            &format!("SELECT count(*) FROM pages p WHERE {IN_TREE}"),
            [&project],
            |row| row.get(0),
        )?;
        let top = query_all(
            connection,
            &format!(
                "SELECT t.id, t.slug, v.title, 0 FROM (
                     SELECT p.id, p.slug, p.version, p.position, pr.position AS at
                     FROM pages p JOIN projects pr ON pr.id = p.project_id
                     WHERE +p.parent_id IS NULL AND {IN_TREE}
                     ORDER BY pr.position, p.position, p.id LIMIT ?2) t
                 JOIN page_versions v ON v.page_id = t.id AND v.number = t.version
                 ORDER BY t.at, t.position, t.id"
            ),
            (&project, limit as i64),
            ref_from_row,
        )?;
        Ok((count, top))
    })
}

/// The whole tree, without the archived pages: that of each project, one after the other.
pub fn tree(app: &App, actor: &Actor, slug: &str) -> Result<Vec<TreeNode>> {
    tree_of(app, actor, slug, None)
}

/// `tree`, of one project if it is given, by id or slug.
pub fn tree_of(
    app: &App,
    actor: &Actor,
    slug: &str,
    project: Option<&str>,
) -> Result<Vec<TreeNode>> {
    type Children = HashMap<Option<String>, Vec<TreeNode>>;
    fn take(children: &mut Children, parent: Option<String>) -> Vec<TreeNode> {
        let mut nodes = children.remove(&parent).unwrap_or_default();
        for node in &mut nodes {
            node.children = take(children, Some(node.id.clone()));
        }
        nodes
    }
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let projects = Projects::of(connection, access)?;
        let rows = query_all(
            connection,
            &format!(
                "SELECT p.id, p.slug, v.title, p.parent_id, p.project_id FROM pages p
                 JOIN projects pr ON pr.id = p.project_id
                 JOIN page_versions v ON v.page_id = p.id AND v.number = p.version
                 WHERE {IN_TREE} ORDER BY pr.position, p.position, p.id"
            ),
            [projects.filter(project)?],
            |row| {
                let parent: Option<String> = row.get(3)?;
                let project = projects.of_row(&row.get::<_, String>(4)?)?;
                let node = TreeNode {
                    id: row.get(0)?,
                    slug: row.get(1)?,
                    title: row.get(2)?,
                    project: project
                        .told()
                        .filter(|_| parent.is_none())
                        .map(str::to_owned),
                    children: Vec::new(),
                };
                Ok((parent, node))
            },
        )?;
        let mut children = Children::new();
        for (parent, node) in rows {
            children.entry(parent).or_default().push(node);
        }
        Ok(take(&mut children, None))
    })
}

/// The pages above this one, from the top of the tree.
pub fn ancestors(app: &App, actor: &Actor, slug: &str, page: &str) -> Result<Vec<PageRef>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let page = find(connection, access, page)?;
        query_all(
            connection,
            concat!(
                "WITH RECURSIVE up (id, distance) AS (
                 SELECT parent_id, 1 FROM pages WHERE id = ?1
                 UNION ALL
                 SELECT p.parent_id, up.distance + 1 FROM pages p JOIN up ON p.id = up.id
             )
             SELECT p.id, p.slug, v.title, ",
                page_archived_at!(),
                " IS NOT NULL FROM up
             JOIN pages p ON p.id = up.id
             JOIN page_versions v ON v.page_id = p.id AND v.number = p.version
             ORDER BY up.distance DESC"
            ),
            [&page.id],
            ref_from_row,
        )
    })
}

/// How many levels down this page is, 1 at the top of the tree.
fn level(connection: &Connection, id: &str) -> Result<i64> {
    Ok(connection.query_row(
        "WITH RECURSIVE up (id) AS (
             SELECT ?1 UNION ALL
             SELECT p.parent_id FROM pages p JOIN up ON p.id = up.id WHERE p.parent_id IS NOT NULL
         ) SELECT count(*) FROM up",
        [id],
        |row| row.get(0),
    )?)
}

/// The page and those under it, with how far down each is. Of an active page, the active ones; of
/// an archived one, those archived along with it.
fn subtree(connection: &Connection, id: &str) -> Result<Vec<(String, i64)>> {
    query_all(
        connection,
        "WITH RECURSIVE down (id, distance) AS (
             SELECT ?1, 0 UNION ALL
             SELECT c.id, down.distance + 1 FROM pages c JOIN down ON c.parent_id = down.id
             WHERE c.archive_root IS (SELECT archive_root FROM pages WHERE id = ?1)
         ) SELECT id, distance FROM down ORDER BY distance",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

/// The page and everything under it, archived or not, each with its own archiving: what has one project.
const ALL_UNDER: &str = "WITH RECURSIVE down (id) AS (
         SELECT ?1 UNION ALL SELECT c.id FROM pages c JOIN down ON c.parent_id = down.id
     ) SELECT id FROM down";

fn fits(connection: &Connection, parent: &str, subtree: &[(String, i64)]) -> Result<bool> {
    let below = subtree.last().map_or(0, |(_, distance)| distance + 1);
    Ok(level(connection, parent)? + below <= MAX_DEPTH)
}

/// Numbers the children of `parent`, or the top of the tree of `project`, from 0, with one of them put at a position if
/// asked.
fn arrange(
    tx: &WriteTx,
    project: &str,
    parent: Option<&str>,
    put: Option<(&str, usize)>,
) -> Result<()> {
    let mut ids: Vec<String> = query_all(
        tx,
        "SELECT id FROM pages
         WHERE project_id = ?1 AND parent_id IS ?2 AND place = 'wiki' AND archived_at IS NULL
         ORDER BY position, id",
        (project, parent),
        |row| row.get(0),
    )?;
    if let Some((id, position)) = put {
        ids.retain(|other| other != id);
        ids.insert(position.min(ids.len()), id.to_owned());
    }
    // In one statement: there may be many, and nobody else writes meanwhile.
    tx.execute(
        "UPDATE pages SET position = wanted.key FROM json_each(?1) wanted
         WHERE pages.id = wanted.value AND pages.position IS NOT wanted.key",
        [json!(ids).to_string()],
    )?;
    Ok(())
}

fn invalid_parent(message: &str) -> Error {
    Error::invalid("parent", message)
}

fn find_parent(tx: &WriteTx, access: &Access, reference: &str) -> Result<Current> {
    find(tx, access, reference).map_err(|error| match error {
        Error::NotFound(_) => invalid_parent("no such page"),
        other => other,
    })
}

/// The project that a page goes to with its parent, which has to be the one that is `asked` for, if any is.
pub(super) fn project_of_parent(
    tx: &WriteTx,
    access: &Access,
    projects: &Projects,
    asked: Option<&str>,
    parent: &str,
) -> Result<ProjectRef> {
    let project = projects.find(&find_parent(tx, access, parent)?.project)?;
    if let Some(asked) = asked
        && projects.find(asked)?.id != project.id
    {
        return Err(projects::Refusal::Elsewhere {
            what: "parent",
            project: project.slug,
        }
        .into());
    }
    match project.archived {
        true => Err(projects::Refusal::Archived(project.slug).into()),
        false => Ok(project),
    }
}

/// Somewhere a page may go.
pub(super) struct Target {
    place: Place,
    project: ProjectRef,
    pub parent: Option<PageRef>,
}

impl Target {
    /// Checks that the page, with what is under it, may go there.
    pub fn check(tx: &WriteTx, access: &Access, id: &str, to: &Move) -> Result<Self> {
        let subtree = subtree(tx, id)?;
        if to.place == Place::Loose {
            if to.parent.is_some() || to.position.is_some() {
                return Err(Error::invalid(
                    "place",
                    "a loose page has no parent or position",
                ));
            }
            if subtree.len() > 1 {
                return Err(Error::Conflict(
                    "this page has pages under it: move or archive them first".into(),
                ));
            }
        }
        let projects = Projects::of(tx, access)?;
        let asked = to.project.as_deref();
        let project = match (&to.parent, asked) {
            (Some(parent), _) => project_of_parent(tx, access, &projects, asked, parent)?,
            (None, Some(_)) => projects.for_new(asked)?,
            (None, None) => projects.find(&find(tx, access, id)?.project)?,
        };
        let parent = match &to.parent {
            None => None,
            Some(reference) => {
                let invalid = invalid_parent;
                let parent = find_parent(tx, access, reference)?;
                if parent.archive_root.is_some() {
                    return Err(invalid("that page is archived"));
                }
                if parent.place == Place::Loose {
                    return Err(invalid("that page is loose, outside the tree"));
                }
                if subtree.iter().any(|(id, _)| *id == parent.id) {
                    return Err(invalid("a page cannot go under itself"));
                }
                if !fits(tx, &parent.id, &subtree)? {
                    let message = format!("the tree has at most {MAX_DEPTH} levels");
                    return Err(invalid(&message));
                }
                Some(PageRef {
                    id: parent.id,
                    slug: parent.slug,
                    title: parent.title,
                    archived: false,
                })
            }
        };
        Ok(Self {
            place: to.place,
            project,
            parent,
        })
    }

    /// Puts the page there, and everything under it in the same project. Its old siblings keep their numbers.
    pub fn put(&self, tx: &WriteTx, id: &str, position: Option<usize>) -> Result<()> {
        let parent = self.parent.as_ref().map(|parent| parent.id.as_str());
        let in_tree = self.place == Place::Wiki;
        tx.execute(
            "UPDATE pages SET place = ?2, parent_id = ?3, position = ?4 WHERE id = ?1",
            (id, self.place, parent, in_tree.then_some(0)),
        )?;
        let project = self.project.id.as_str();
        tx.execute(
            &format!(
                "UPDATE pages SET project_id = ?2 WHERE project_id <> ?2 AND id IN ({ALL_UNDER})"
            ),
            (id, project),
        )?;
        if in_tree {
            arrange(
                tx,
                project,
                parent,
                Some((id, position.unwrap_or(usize::MAX))),
            )?;
        }
        Ok(())
    }
}

/// Where a page is, for a reader of the event log. Its project is said if the workspace has several.
fn whereabouts(tx: &WriteTx, access: &Access, id: &str) -> Result<Value> {
    let (place, position, parent_id, parent_title, project) = tx.query_row(
        "SELECT p.place, p.position, p.parent_id, v.title, p.project_id FROM pages p
         LEFT JOIN pages parent ON parent.id = p.parent_id
         LEFT JOIN page_versions v ON v.page_id = parent.id AND v.number = parent.version
         WHERE p.id = ?1",
        [id],
        |row| {
            Ok((
                row.get::<_, Place>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
            ))
        },
    )?;
    let parent = parent_id.map(|id| json!({ "id": id, "title": parent_title }));
    let mut there = json!({ "place": place, "parent": parent, "position": position });
    let project = Projects::of(tx, access)?.find(&project)?;
    if !project.alone {
        there["project"] = project.name.into();
    }
    Ok(there)
}

/// Moves a page, with everything under it, within the tree, into it or out of it.
pub fn move_to(app: &App, actor: &Actor, slug: &str, page: &str, to: Move) -> Result<PageInfo> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let page = find(tx, access, page)?;
        page.must_be_active(tx, access)?;
        let target = Target::check(tx, access, &page.id, &to)?;
        let parent_id = target.parent.as_ref().map(|parent| &parent.id);
        let stays = target.place == page.place
            && parent_id == page.parent_id.as_ref()
            && target.project.id == page.project;
        if !stays || to.position.is_some() {
            let from = whereabouts(tx, access, &page.id)?;
            target.put(tx, &page.id, to.position)?;
            if !stays && page.place == Place::Wiki {
                arrange(tx, &page.project, page.parent_id.as_deref(), None)?;
            }
            let to = whereabouts(tx, access, &page.id)?;
            if from != to {
                let payload = json!({ "title": page.title, "from": from, "to": to });
                record(tx, access, &page.id, "moved", payload)?;
            }
        }
        info(tx, access, &page.id)
    })
}

fn check_archivable(connection: &Connection, subtree: &[(String, i64)]) -> Result<()> {
    let (entries, characters) = MAX_ARCHIVED;
    let ids: Vec<&str> = subtree.iter().map(|(id, _)| id.as_str()).collect();
    let size: i64 = connection.query_row(
        "SELECT coalesce(sum(v.size), 0) FROM json_each(?1) wanted JOIN pages p ON p.id = wanted.value
         JOIN page_versions v ON v.page_id = p.id AND v.number = p.version",
        [json!(ids).to_string()],
        |row| row.get(0),
    )?;
    let files: i64 = connection.query_row(
        "SELECT count(*) FROM json_each(?1) wanted JOIN attachments f ON f.page_id = wanted.value",
        [json!(ids).to_string()],
        |row| row.get(0),
    )?;
    let pages = ids.len() as i64;
    // One page alone always fits: it has a limit of its own for each.
    if pages + files <= entries && size <= characters {
        return Ok(());
    }
    Err(Error::Conflict(format!(
        "with the pages under it, it is {pages} pages with {files} files and {size} characters: at most \
         {entries} pages and files, and {characters} characters, are archived at once, so archive some of \
         them first"
    )))
}

/// Archives a page and everything under it: out of the tree, the lists and the search, and
/// read-only. It can still be read, and links to it still work.
pub fn archive(app: &App, actor: &Actor, slug: &str, page: &str) -> Result<PageInfo> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let page = find(tx, access, page)?;
        if page.archive_root.is_none() {
            page.must_be_active(tx, access)?;
            let subtree = subtree(tx, &page.id)?;
            check_archivable(tx, &subtree)?;
            let now = Timestamp::now();
            for (id, _) in &subtree {
                tx.execute(
                    "UPDATE pages SET archived_at = ?2, archive_root = ?3 WHERE id = ?1",
                    (id, now, &page.id),
                )?;
                tx.unindex(access, "page", id)?;
                attachments::index_page(tx, access, id, false)?;
            }
            if page.place == Place::Wiki {
                arrange(tx, &page.project, page.parent_id.as_deref(), None)?;
            }
            let payload = json!({ "title": page.title, "descendants": subtree.len() - 1 });
            record(tx, access, &page.id, "archived", payload)?;
        }
        info(tx, access, &page.id)
    })
}

/// Brings a page back with everything that was archived along with it. It returns to its place, or
/// to the end of the top level if its parent is no longer in the tree.
pub fn unarchive(app: &App, actor: &Actor, slug: &str, page: &str) -> Result<PageInfo> {
    app.write(actor, slug, Role::Member, |tx, access| {
        let page = find(tx, access, page)?;
        match &page.archive_root {
            None if page.project_archived => {}
            None => return info(tx, access, &page.id),
            Some(root) if *root != page.id => {
                let root = info(tx, access, root)?.slug;
                let message = format!("archived along with the page {root}: unarchive that one");
                return Err(Error::Conflict(message));
            }
            Some(_) => {}
        }
        if page.project_archived {
            page.must_be_active(tx, access)?;
        }
        let subtree = subtree(tx, &page.id)?;
        for (id, _) in &subtree {
            tx.execute(
                "UPDATE pages SET archived_at = NULL, archive_root = NULL WHERE id = ?1",
                [id],
            )?;
            let Current { title, body, .. } = find(tx, access, id)?;
            index(tx, access, id, &title, &body)?;
            attachments::index_page(tx, access, id, true)?;
        }
        if page.place == Place::Wiki {
            let parent = match &page.parent_id {
                None => None,
                Some(parent) => {
                    let parent = find(tx, access, parent)?;
                    let there = parent.archive_root.is_none() && parent.place == Place::Wiki;
                    (there && fits(tx, &parent.id, &subtree)?).then_some(parent.id)
                }
            };
            let position = match page.position {
                Some(position) if parent == page.parent_id => position as usize,
                _ => usize::MAX,
            };
            tx.execute(
                "UPDATE pages SET parent_id = ?2 WHERE id = ?1",
                (&page.id, &parent),
            )?;
            arrange(
                tx,
                &page.project,
                parent.as_deref(),
                Some((&page.id, position)),
            )?;
        }
        let payload = json!({ "title": page.title, "descendants": subtree.len() - 1 });
        record(tx, access, &page.id, "unarchived", payload)?;
        info(tx, access, &page.id)
    })
}
