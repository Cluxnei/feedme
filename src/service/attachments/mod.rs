//! Files attached to cards and pages, and shown in the texts that name them as `attachment:ID`.
//!
//! - Members attach and remove, whoever holds the card's claim: a file is about the work, as a comment
//!   is. An archived page takes no change, and this is one.
//! - An event of the card or the page tells of it.
//! - Removing one deletes its bytes for good, unlike anything else here: they are what fills a disk, and
//!   what someone may have attached by mistake.
//! - The bytes are in the database (see the migration), in pieces, and only `chunk`, `content` and
//!   `thumbnail` read them.

pub mod content;
mod metadata;

use std::collections::{BTreeSet, HashMap};

use pulldown_cmark::{Event, Parser, Tag};
use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::access::{Access, Actor, Role};
use super::board::cards::{self, Card};
use super::board::{self, Person};
use super::search::Entry;
use super::wiki::{self, PageRef};
use super::{new_id, query_all};
use crate::db::WriteTx;
use crate::page::{Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Error, Result};
pub use content::Upload;

/// How a text names a file.
pub const SCHEME: &str = "attachment:";

/// On one card or page. More than this is an archive, and goes better as one.
const MAX_FILES: i64 = 100;

pub const CHUNK: usize = 256 * 1024;

const MB: u64 = 1024 * 1024;

/// A text whose links to files are only what they say: `![shot](attachment:0197…)` is `![shot]`.
pub(super) fn without_ids(text: &str) -> String {
    let mut parts = text.split("](attachment:");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push(']');
        match part.split_once(')') {
            Some((id, rest)) if id.len() <= 36 => out += rest,
            _ => {
                out.push('(');
                out += SCHEME;
                out += part;
            }
        }
    }
    out
}

/// What a file is attached to, by any reference that finds it.
#[derive(Debug, Clone)]
pub enum Owner {
    Card(String),
    Page(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct Attachment {
    #[serde(flatten)]
    pub file: FileRef,
    /// Of the file as it is kept, which for a photo is without its metadata.
    pub sha256: String,
    /// The key of the card it is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<String>,
    /// The slug of the page it is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    pub author: Person,
    pub created_at: Timestamp,
}

/// Enough to show a file, or a link to it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRef {
    pub id: String,
    pub name: String,
    /// From its bytes. `image/…` is one that can be shown, and anything else is only for download.
    #[serde(rename = "type")]
    pub kind: String,
    pub size: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Whether there is a small copy of it.
    #[serde(default, skip_serializing)]
    pub thumbnail: bool,
}

impl FileRef {
    pub fn is_image(&self) -> bool {
        self.width.is_some()
    }
}

/// The `FileRef`s of a card or a page as a JSON array, for a query where `owner` is its id.
pub(super) fn refs(column: &str, owner: &str) -> String {
    format!(
        "(SELECT json_group_array(json_object('id', f.id, 'name', f.name, 'type', f.type,
                     'size', f.size, 'width', f.width, 'height', f.height,
                     'thumbnail', json(iif(t.attachment_id IS NULL, 'false', 'true')))
                 ORDER BY f.id)
          FROM attachments f LEFT JOIN attachment_thumbnails t ON t.attachment_id = f.id
          WHERE f.{column} = {owner})"
    )
}

pub(super) fn of_page(connection: &Connection, page_id: &str) -> Result<Vec<FileRef>> {
    let refs = refs("page_id", "?1");
    let json: String =
        connection.query_row(&format!("SELECT {refs}"), [page_id], |row| row.get(0))?;
    serde_json::from_str(&json).map_err(Error::internal)
}

const SELECT: &str = "
    SELECT f.id, f.name, f.type, f.size, f.width, f.height, t.attachment_id IS NOT NULL, f.sha256,
           c.key, p.slug, f.author_kind, f.author_id, coalesce(u.display_name, a.name), f.created_at
    FROM attachments f
    LEFT JOIN attachment_thumbnails t ON t.attachment_id = f.id
    LEFT JOIN cards c ON c.id = f.card_id
    LEFT JOIN pages p ON p.id = f.page_id
    LEFT JOIN users u ON f.author_kind = 'user' AND u.id = f.author_id
    LEFT JOIN agents a ON f.author_kind = 'agent' AND a.id = f.author_id";

fn from_row(row: &Row) -> rusqlite::Result<Attachment> {
    Ok(Attachment {
        file: FileRef {
            id: row.get(0)?,
            name: row.get(1)?,
            kind: row.get(2)?,
            size: row.get(3)?,
            width: row.get(4)?,
            height: row.get(5)?,
            thumbnail: row.get(6)?,
        },
        sha256: row.get(7)?,
        card: row.get(8)?,
        page: row.get(9)?,
        author: Person {
            kind: row.get(10)?,
            id: row.get(11)?,
            name: row.get(12)?,
        },
        created_at: row.get(13)?,
    })
}

/// The workspace's file with this id. Every way to a file goes through here.
fn find(connection: &Connection, access: &Access, id: &str) -> Result<Attachment> {
    connection
        .prepare_cached(&format!("{SELECT} WHERE f.workspace_id = ?1 AND f.id = ?2"))?
        .query_row((&access.workspace.id, id), from_row)
        .optional()?
        .ok_or(Error::NotFound("attachment"))
}

pub fn get(app: &App, actor: &Actor, slug: &str, id: &str) -> Result<Attachment> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        find(connection, &access, id)
    })
}

/// Newest first: of a card, of a page, or all of the workspace's.
pub fn list(
    app: &App,
    actor: &Actor,
    slug: &str,
    owner: Option<&Owner>,
    page: &PageRequest,
) -> Result<Page<Attachment>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let (card, wiki_page) = match owner {
            None => (None, None),
            Some(Owner::Card(card)) => (Some(cards::find(connection, &access, card)?.id), None),
            Some(Owner::Page(page)) => (None, Some(wiki::find_ref(connection, &access, page)?.id)),
        };
        let rows = query_all(
            connection,
            &format!(
                "{SELECT} WHERE f.workspace_id = ?1 AND (?2 IS NULL OR f.card_id = ?2)
                   AND (?3 IS NULL OR f.page_id = ?3) AND (?4 IS NULL OR f.id < ?4)
                 ORDER BY f.id DESC LIMIT ?5"
            ),
            (
                &access.workspace.id,
                card,
                wiki_page,
                page.after::<String>()?,
                page.fetch(),
            ),
            from_row,
        )?;
        Ok(Page::build(rows, page, |found| found.file.id.clone()))
    })
}

/// A card or a page that takes files.
enum Target {
    Card(Box<Card>),
    Page(PageRef),
}

impl Target {
    fn find(connection: &Connection, access: &Access, owner: &Owner) -> Result<Self> {
        match owner {
            Owner::Card(card) => Ok(Self::Card(cards::find(connection, access, card)?.into())),
            Owner::Page(page) => {
                let page = wiki::find_ref(connection, access, page)?;
                if page.archived {
                    return Err(Error::Conflict(
                        "this page is archived: unarchive it first".into(),
                    ));
                }
                Ok(Self::Page(page))
            }
        }
    }

    /// The ids for the two columns.
    fn ids(&self) -> (Option<&str>, Option<&str>) {
        match self {
            Self::Card(card) => (Some(&card.id), None),
            Self::Page(page) => (None, Some(&page.id)),
        }
    }

    fn record(&self, tx: &WriteTx, access: &Access, verb: &str, file: &FileRef) -> Result<()> {
        let mut payload = json!({ "file": file.name, "attachment_id": file.id });
        match self {
            Self::Card(card) => {
                card.record(tx, access, verb, payload)?;
                cards::touch(tx, &card.id, false)
            }
            Self::Page(page) => {
                payload["title"] = page.title.as_str().into();
                payload["slug"] = page.slug.as_str().into();
                wiki::record(tx, access, &page.id, verb, payload)
            }
        }
    }
}

/// Starts a change, as the board's own do.
fn open(tx: &WriteTx, actor: &Actor, slug: &str, owner: &Owner) -> Result<(Access, Target)> {
    let access = match owner {
        Owner::Card(_) => board::open(tx, actor, slug)?,
        Owner::Page(_) => Access::require(tx, actor, slug, Role::Member)?,
    };
    let target = Target::find(tx, &access, owner)?;
    Ok((access, target))
}

pub fn too_large(app: &App) -> Error {
    let limit = app.config().max_file / MB;
    Error::TooLarge(format!("a file can have at most {limit} MB"))
}

/// Refuses `size` more bytes that do not fit, in the file or in the workspace.
fn check_room(connection: &Connection, app: &App, access: &Access, size: u64) -> Result<()> {
    if size > app.config().max_file {
        return Err(too_large(app));
    }
    let used: i64 = connection.query_row(
        "SELECT coalesce(sum(size), 0) FROM attachments WHERE workspace_id = ?1",
        [&access.workspace.id],
        |row| row.get(0),
    )?;
    let limit = app.config().max_files_total;
    if used as u64 + size > limit {
        return Err(Error::Full(format!(
            "the workspace's files take {:.1} of the {} MB they can: remove some, or ask who runs \
             the server for more",
            used as f64 / MB as f64,
            limit / MB
        )));
    }
    Ok(())
}

/// Whether a file could be attached now, to say so before it is sent. `size` is 0 if not known.
pub fn check(app: &App, actor: &Actor, slug: &str, owner: &Owner, size: u64) -> Result<()> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Member)?;
        Target::find(connection, &access, owner)?;
        check_room(connection, app, &access, size)
    })
}

/// Attaches the file. If the same file with the same name is there already, that is the answer, so
/// that sending it again after a lost connection does no harm.
pub fn attach(
    app: &App,
    actor: &Actor,
    slug: &str,
    owner: &Owner,
    upload: &Upload,
) -> Result<Attachment> {
    app.write(|tx| {
        let (access, target) = open(tx, actor, slug, owner)?;
        attach_in(tx, app, &access, &target, upload)
    })
}

/// Attaches to a card in the transaction of a comment that shows it.
pub(super) fn attach_to_card(
    tx: &WriteTx,
    app: &App,
    access: &Access,
    card: &Card,
    upload: &Upload,
) -> Result<Attachment> {
    attach_in(tx, app, access, &Target::Card(card.clone().into()), upload)
}

fn attach_in(
    tx: &WriteTx,
    app: &App,
    access: &Access,
    target: &Target,
    upload: &Upload,
) -> Result<Attachment> {
    let author = access
        .actor
        .id()
        .ok_or_else(|| Error::Forbidden("a file has an author".into()))?;
    let (card, page) = target.ids();
    let same: Option<String> = tx
        .query_row(
            "SELECT id FROM attachments
             WHERE (card_id = ?1 OR page_id = ?2) AND sha256 = ?3 AND name = ?4",
            (card, page, &upload.sha256, &upload.name),
            |row| row.get(0),
        )
        .optional()?;
    if let Some(id) = same {
        return find(tx, access, &id);
    }
    check_room(tx, app, access, upload.bytes.len() as u64)?;
    let there: i64 = tx.query_row(
        "SELECT count(*) FROM attachments WHERE card_id = ?1 OR page_id = ?2",
        (card, page),
        |row| row.get(0),
    )?;
    if there >= MAX_FILES {
        return Err(Error::Conflict(format!(
            "there are {MAX_FILES} files here already, the most there can be"
        )));
    }
    let id = new_id();
    let image = upload.image.as_ref();
    tx.execute(
        "INSERT INTO attachments (id, workspace_id, card_id, page_id, name, type, size, sha256, width,
                                  height, author_kind, author_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        (
            &id,
            &access.workspace.id,
            card,
            page,
            &upload.name,
            upload.kind,
            upload.bytes.len() as i64,
            &upload.sha256,
            image.map(|image| image.width),
            image.map(|image| image.height),
            access.actor.kind(),
            author,
            Timestamp::now(),
        ),
    )?;
    let mut chunks = tx.prepare_cached(
        "INSERT INTO attachment_chunks (attachment_id, number, bytes) VALUES (?1, ?2, ?3)",
    )?;
    for (number, bytes) in upload.bytes.chunks(CHUNK).enumerate() {
        chunks.execute((&id, number as i64, bytes))?;
    }
    if let Some((kind, bytes)) = image.and_then(|image| image.thumbnail.as_ref()) {
        tx.execute(
            "INSERT INTO attachment_thumbnails (attachment_id, type, bytes) VALUES (?1, ?2, ?3)",
            (&id, kind, bytes),
        )?;
    }
    let attachment = find(tx, access, &id)?;
    index(tx, access, &id, &upload.name)?;
    target.record(tx, access, "file_attached", &attachment.file)?;
    Ok(attachment)
}

/// Deletes the file, for good.
pub fn remove(app: &App, actor: &Actor, slug: &str, id: &str) -> Result<()> {
    app.write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Member)?;
        let found = find(tx, &access, id)?;
        let owner = match (found.card, found.page) {
            (Some(card), _) => Owner::Card(card),
            (None, page) => Owner::Page(page.unwrap_or_default()),
        };
        let (access, target) = open(tx, actor, slug, &owner)?;
        for table in ["attachment_chunks", "attachment_thumbnails"] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE attachment_id = ?1"),
                [id],
            )?;
        }
        tx.execute("DELETE FROM attachments WHERE id = ?1", [id])?;
        tx.unindex(&access, "attachment", id)?;
        target.record(tx, &access, "file_removed", &found.file)
    })
}

fn index(tx: &WriteTx, access: &Access, id: &str, name: &str) -> Result<()> {
    let entry = Entry {
        kind: "attachment",
        subject_id: id,
        title: name,
        body: "",
    };
    tx.index(access, entry)
}

/// Takes the files of a page out of the search as it is archived, or puts them back.
pub(super) fn index_page(tx: &WriteTx, access: &Access, page_id: &str, found: bool) -> Result<()> {
    for file in of_page(tx, page_id)? {
        if found {
            index(tx, access, &file.id, &file.name)?;
        } else {
            tx.unindex(access, "attachment", &file.id)?;
        }
    }
    Ok(())
}

/// One piece of a file, by its number from 0.
pub fn chunk(app: &App, actor: &Actor, slug: &str, id: &str, number: u64) -> Result<Vec<u8>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        connection
            .prepare_cached(
                "SELECT c.bytes FROM attachments f JOIN attachment_chunks c ON c.attachment_id = f.id
                 WHERE f.workspace_id = ?1 AND f.id = ?2 AND c.number = ?3",
            )?
            .query_row((&access.workspace.id, id, number as i64), |row| row.get(0))
            .optional()?
            .ok_or(Error::NotFound("attachment"))
    })
}

/// A whole file.
pub fn content(app: &App, actor: &Actor, slug: &str, id: &str) -> Result<Vec<u8>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let found = find(connection, &access, id)?;
        let mut bytes = Vec::with_capacity(found.file.size as usize);
        let mut chunks = connection.prepare_cached(
            "SELECT bytes FROM attachment_chunks WHERE attachment_id = ?1 ORDER BY number",
        )?;
        let mut rows = chunks.query([id])?;
        while let Some(row) = rows.next()? {
            bytes.extend(row.get_ref(0)?.as_blob().map_err(Error::internal)?);
        }
        Ok(bytes)
    })
}

/// The small copy of an image: its type and bytes.
pub fn thumbnail(app: &App, actor: &Actor, slug: &str, id: &str) -> Result<(String, Vec<u8>)> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        find(connection, &access, id)?;
        connection
            .prepare_cached(
                "SELECT type, bytes FROM attachment_thumbnails WHERE attachment_id = ?1",
            )?
            .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?
            .ok_or(Error::NotFound("thumbnail"))
    })
}

/// The files that a text shows or links to as `attachment:ID`, by id. One that does not exist is not
/// there.
pub fn mentioned(
    app: &App,
    actor: &Actor,
    slug: &str,
    body: &str,
) -> Result<HashMap<String, FileRef>> {
    // Most texts name none.
    if !body.contains(SCHEME) {
        return Ok(HashMap::new());
    }
    let ids: BTreeSet<String> = Parser::new_ext(body, wiki::text::OPTIONS)
        .filter_map(|event| match event {
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                dest_url.strip_prefix(SCHEME).map(str::to_owned)
            }
            _ => None,
        })
        .collect();
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let rows = query_all(
            connection,
            &format!(
                "{SELECT} WHERE f.workspace_id = ?1 AND f.id IN (SELECT value FROM json_each(?2))"
            ),
            (&access.workspace.id, json!(ids).to_string()),
            from_row,
        )?;
        let files = rows.into_iter().map(|found| found.file);
        Ok(files.map(|file| (file.id.clone(), file)).collect())
    })
}

#[cfg(test)]
mod tests {
    use super::without_ids;

    #[test]
    fn the_search_does_not_see_ids() {
        for (text, seen) in [
            (
                "a ![b](attachment:0197) c [d](attachment:1)",
                "a ![b] c [d]",
            ),
            ("[a](attachment:", "[a](attachment:"),
            ("[a](https://b.example)", "[a](https://b.example)"),
        ] {
            assert_eq!(without_ids(text), seen);
        }
    }
}
