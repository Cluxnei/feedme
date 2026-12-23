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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<TreeNode>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    pub place: Place,
    /// None is the top of the tree.
    pub parent: Option<String>,
    /// Among the siblings, from 0. None is last, or no change under the same parent.
    pub position: Option<usize>,
}

/// How many pages the tree has, and the first of those at its top, for who does not need it whole.
pub fn top(app: &App, actor: &Actor, slug: &str, limit: usize) -> Result<(i64, Vec<PageRef>)> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let count = connection.query_row(
            "SELECT count(*) FROM pages
             WHERE workspace_id = ?1 AND place = 'wiki' AND archived_at IS NULL",
            [&access.workspace.id],
            |row| row.get(0),
        )?;
        let top = query_all(
            connection,
            "SELECT p.id, p.slug, v.title, 0 FROM (
                 SELECT id, slug, version, position FROM pages
                 WHERE workspace_id = ?1 AND +parent_id IS NULL AND place = 'wiki' AND archived_at IS NULL
                 ORDER BY position, id LIMIT ?2) p
             JOIN page_versions v ON v.page_id = p.id AND v.number = p.version
             ORDER BY p.position, p.id",
            (&access.workspace.id, limit as i64),
            ref_from_row,
        )?;
        Ok((count, top))
    })
}

/// The whole tree, without the archived pages.
pub fn tree(app: &App, actor: &Actor, slug: &str) -> Result<Vec<TreeNode>> {
    type Children = HashMap<Option<String>, Vec<TreeNode>>;
    fn take(children: &mut Children, parent: Option<String>) -> Vec<TreeNode> {
        let mut nodes = children.remove(&parent).unwrap_or_default();
        for node in &mut nodes {
            node.children = take(children, Some(node.id.clone()));
        }
        nodes
    }
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let rows = query_all(
            connection,
            "SELECT p.id, p.slug, v.title, p.parent_id FROM pages p
             JOIN page_versions v ON v.page_id = p.id AND v.number = p.version
             WHERE p.workspace_id = ?1 AND p.place = 'wiki' AND p.archived_at IS NULL
             ORDER BY p.position, p.id",
            [&access.workspace.id],
            |row| {
                let node = TreeNode {
                    id: row.get(0)?,
                    slug: row.get(1)?,
                    title: row.get(2)?,
                    children: Vec::new(),
                };
                Ok((row.get(3)?, node))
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
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let page = find(connection, &access, page)?;
        query_all(
            connection,
            "WITH RECURSIVE up (id, distance) AS (
                 SELECT parent_id, 1 FROM pages WHERE id = ?1
                 UNION ALL
                 SELECT p.parent_id, up.distance + 1 FROM pages p JOIN up ON p.id = up.id
             )
             SELECT p.id, p.slug, v.title, p.archived_at IS NOT NULL FROM up
             JOIN pages p ON p.id = up.id
             JOIN page_versions v ON v.page_id = p.id AND v.number = p.version
             ORDER BY up.distance DESC",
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

fn fits(connection: &Connection, parent: &str, subtree: &[(String, i64)]) -> Result<bool> {
    let below = subtree.last().map_or(0, |(_, distance)| distance + 1);
    Ok(level(connection, parent)? + below <= MAX_DEPTH)
}

/// Numbers the children of `parent` from 0, with one of them put at a position if asked.
fn arrange(
    tx: &WriteTx,
    access: &Access,
    parent: Option<&str>,
    put: Option<(&str, usize)>,
) -> Result<()> {
    let mut ids: Vec<String> = query_all(
        tx,
        "SELECT id FROM pages
         WHERE workspace_id = ?1 AND parent_id IS ?2 AND place = 'wiki' AND archived_at IS NULL
         ORDER BY position, id",
        (&access.workspace.id, parent),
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

/// Somewhere a page may go.
pub(super) struct Target {
    place: Place,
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
        let parent = match &to.parent {
            None => None,
            Some(reference) => {
                let invalid = |message: &str| Error::invalid("parent", message);
                let parent = find(tx, access, reference).map_err(|error| match error {
                    Error::NotFound(_) => invalid("no such page"),
                    other => other,
                })?;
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
            parent,
        })
    }

    /// Puts the page there. Its old siblings keep their numbers.
    pub fn put(
        &self,
        tx: &WriteTx,
        access: &Access,
        id: &str,
        position: Option<usize>,
    ) -> Result<()> {
        let parent = self.parent.as_ref().map(|parent| parent.id.as_str());
        let in_tree = self.place == Place::Wiki;
        tx.execute(
            "UPDATE pages SET place = ?2, parent_id = ?3, position = ?4 WHERE id = ?1",
            (id, self.place, parent, in_tree.then_some(0)),
        )?;
        if in_tree {
            arrange(
                tx,
                access,
                parent,
                Some((id, position.unwrap_or(usize::MAX))),
            )?;
        }
        Ok(())
    }
}

/// Where a page is, for a reader of the event log.
fn whereabouts(tx: &WriteTx, id: &str) -> Result<Value> {
    let (place, position, parent_id, parent_title) = tx.query_row(
        "SELECT p.place, p.position, p.parent_id, v.title FROM pages p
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
            ))
        },
    )?;
    let parent = parent_id.map(|id| json!({ "id": id, "title": parent_title }));
    Ok(json!({ "place": place, "parent": parent, "position": position }))
}

/// Moves a page, with everything under it, within the tree, into it or out of it.
pub fn move_to(app: &App, actor: &Actor, slug: &str, page: &str, to: Move) -> Result<PageInfo> {
    app.write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Member)?;
        let page = find(tx, &access, page)?;
        page.must_be_active()?;
        let target = Target::check(tx, &access, &page.id, &to)?;
        let parent_id = target.parent.as_ref().map(|parent| &parent.id);
        let stays = target.place == page.place && parent_id == page.parent_id.as_ref();
        if !stays || to.position.is_some() {
            let from = whereabouts(tx, &page.id)?;
            target.put(tx, &access, &page.id, to.position)?;
            if !stays && page.place == Place::Wiki {
                arrange(tx, &access, page.parent_id.as_deref(), None)?;
            }
            let to = whereabouts(tx, &page.id)?;
            if from != to {
                let payload = json!({ "title": page.title, "from": from, "to": to });
                record(tx, &access, &page.id, "moved", payload)?;
            }
        }
        info(tx, &page.id)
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
    app.write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Member)?;
        let page = find(tx, &access, page)?;
        if page.archive_root.is_none() {
            let subtree = subtree(tx, &page.id)?;
            check_archivable(tx, &subtree)?;
            let now = Timestamp::now();
            for (id, _) in &subtree {
                tx.execute(
                    "UPDATE pages SET archived_at = ?2, archive_root = ?3 WHERE id = ?1",
                    (id, now, &page.id),
                )?;
                tx.unindex(&access, "page", id)?;
                attachments::index_page(tx, &access, id, false)?;
            }
            if page.place == Place::Wiki {
                arrange(tx, &access, page.parent_id.as_deref(), None)?;
            }
            let payload = json!({ "title": page.title, "descendants": subtree.len() - 1 });
            record(tx, &access, &page.id, "archived", payload)?;
        }
        info(tx, &page.id)
    })
}

/// Brings a page back with everything that was archived along with it. It returns to its place, or
/// to the end of the top level if its parent is no longer in the tree.
pub fn unarchive(app: &App, actor: &Actor, slug: &str, page: &str) -> Result<PageInfo> {
    app.write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Member)?;
        let page = find(tx, &access, page)?;
        match &page.archive_root {
            None => return info(tx, &page.id),
            Some(root) if *root != page.id => {
                let root = info(tx, root)?.slug;
                let message = format!("archived along with the page {root}: unarchive that one");
                return Err(Error::Conflict(message));
            }
            Some(_) => {}
        }
        let subtree = subtree(tx, &page.id)?;
        for (id, _) in &subtree {
            tx.execute(
                "UPDATE pages SET archived_at = NULL, archive_root = NULL WHERE id = ?1",
                [id],
            )?;
            let Current { title, body, .. } = find(tx, &access, id)?;
            index(tx, &access, id, &title, &body)?;
            attachments::index_page(tx, &access, id, true)?;
        }
        if page.place == Place::Wiki {
            let parent = match &page.parent_id {
                None => None,
                Some(parent) => {
                    let parent = find(tx, &access, parent)?;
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
            arrange(tx, &access, parent.as_deref(), Some((&page.id, position)))?;
        }
        let payload = json!({ "title": page.title, "descendants": subtree.len() - 1 });
        record(tx, &access, &page.id, "unarchived", payload)?;
        info(tx, &page.id)
    })
}
