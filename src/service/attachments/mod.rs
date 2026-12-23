//! Files attached to cards and pages, and shown in the texts that name them as `attachment:ID`.
//!
//! - Members attach and remove, whoever holds the card's claim: a file is about the work, as a comment
//!   is. An archived page takes no change, and this is one.
//! - An event of the card or the page tells of it.
//! - The bytes are in the store (`crate::store`), under ids. They go there before the row that tells of
//!   them, and out of it well after: see `cleaning`. So a row always has its bytes, in a database
//!   restored from a backup too, and what goes wrong half way leaves an object that nobody sees.
//! - Every way to the bytes checks the access first, and none is a transaction.

pub mod cleaning;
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
use crate::store::StoreError;
use crate::time::Timestamp;
use crate::{App, Error, Result};
pub use content::Upload;

/// How a text names a file.
pub const SCHEME: &str = "attachment:";

/// On one card or page. More than this is an archive, and goes better as one.
const MAX_FILES: i64 = 100;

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
                     'thumbnail', json(iif(f.thumbnail IS NULL, 'false', 'true')))
                 ORDER BY f.id)
          FROM attachments f WHERE f.{column} = {owner})"
    )
}

pub(super) fn of_page(connection: &Connection, page_id: &str) -> Result<Vec<FileRef>> {
    let refs = refs("page_id", "?1");
    let json: String =
        connection.query_row(&format!("SELECT {refs}"), [page_id], |row| row.get(0))?;
    serde_json::from_str(&json).map_err(Error::internal)
}

const SELECT: &str = "
    SELECT f.id, f.name, f.type, f.size, f.width, f.height, f.thumbnail IS NOT NULL, f.sha256,
           c.key, p.slug, f.author_kind, f.author_id, coalesce(u.display_name, a.name), f.created_at
    FROM attachments f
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

/// The space for files, in bytes.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Room {
    /// The most that one file can have.
    pub max_file: u64,
    /// The most that the workspace's files can take together, and what they take.
    pub max_total: u64,
    pub used: u64,
    /// What files that were removed still take, until they are deleted from the server. With `used`, at
    /// most twice `max_total`.
    pub removed: u64,
}

pub(super) fn room(connection: &Connection, app: &App, access: &Access) -> Result<Room> {
    let sum = |table: &str| -> Result<u64> {
        let sql = format!("SELECT coalesce(sum(size), 0) FROM {table} WHERE workspace_id = ?1");
        let sum: i64 = connection.query_row(&sql, [&access.workspace.id], |row| row.get(0))?;
        Ok(sum as u64)
    };
    Ok(Room {
        max_file: app.config().max_file,
        max_total: app.config().max_files_total,
        used: sum("attachments")?,
        removed: sum("unattached_files")?,
    })
}

/// Refuses `size` more bytes that do not fit, in the file or in the workspace.
fn check_room(connection: &Connection, app: &App, access: &Access, size: u64) -> Result<()> {
    if size > app.config().max_file {
        return Err(too_large(app));
    }
    let Room {
        max_total: limit,
        used,
        removed,
        ..
    } = room(connection, app, access)?;
    if used + size > limit {
        return Err(Error::Full(format!(
            "the workspace's files take {:.1} of the {} MB they can: remove some, or ask who runs \
             the server for more",
            used as f64 / MB as f64,
            limit / MB
        )));
    }
    // Or attaching and removing over and over would fill the disk.
    if used + removed + size > 2 * limit {
        return Err(Error::Full(format!(
            "the workspace has no room until the files removed lately are deleted, {} days after \
             they were removed; who runs the server can do that now",
            app.config().keep_removed_days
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

fn key(workspace_id: &str, id: &str) -> String {
    format!("{workspace_id}/{id}")
}

fn thumbnail_key(workspace_id: &str, id: &str) -> String {
    format!("{workspace_id}/{id}-thumbnail")
}

fn store_error(error: StoreError) -> Error {
    match error {
        // The row says it is there: a database older than what is kept of the removed files.
        StoreError::Missing => Error::NotFound("content of this file"),
        StoreError::Failed(cause) => {
            tracing::warn!("file storage: {cause:#}");
            Error::StorageDown(cause)
        }
    }
}

/// A file whose bytes are in the store, for a row that is yet to be written.
pub(super) struct Stored<'a> {
    pub id: String,
    workspace_id: String,
    upload: &'a Upload,
}

/// Puts the bytes in the store, under a new id. The caller then writes the row, and calls `settle`.
///
/// The database knows of the id before the store does: whatever happens next, and whichever backup is
/// restored, what has no row in the end is deleted when a removed file would be.
pub(super) fn store<'a>(
    app: &App,
    actor: &Actor,
    slug: &str,
    upload: &'a Upload,
) -> Result<Stored<'a>> {
    let id = new_id();
    let workspace_id = app.write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Member)?;
        let size = upload.bytes.len();
        check_room(tx, app, &access, size as u64)?;
        cleaning::begin(tx, app, &access.workspace.id, &id, size as i64)?;
        Ok(access.workspace.id)
    })?;
    let stored = Stored {
        id,
        workspace_id,
        upload,
    };
    let put = || {
        let (workspace, id) = (&stored.workspace_id, &stored.id);
        app.store().put(&key(workspace, id), &upload.bytes)?;
        let image = upload.image.as_ref();
        match image.and_then(|image| image.thumbnail.as_ref()) {
            Some((_, bytes)) => app.store().put(&thumbnail_key(workspace, id), bytes),
            None => Ok(()),
        }
    };
    if let Err(error) = put() {
        discard(app, &stored);
        return Err(store_error(error));
    }
    Ok(stored)
}

/// Takes back what no row was written for, at once, since nothing ever referred to it.
pub(super) fn discard(app: &App, stored: &Stored) {
    if let Err(error) = cleaning::delete_now(app, &stored.workspace_id, &stored.id) {
        tracing::warn!("a file that was not attached stays for now: {error}");
    }
}

/// After the transaction that `result` is from: takes back what it did not use.
pub(super) fn settle<T>(
    app: &App,
    stored: &[Stored],
    result: &Result<T>,
    used: impl Fn(&T, &str) -> bool,
) {
    for file in stored {
        let unused = match result {
            Ok(value) => !used(value, &file.id),
            // It may have been committed all the same.
            Err(Error::Internal(_)) => false,
            Err(_) => true,
        };
        if unused {
            discard(app, file);
        }
    }
}

/// The file with these bytes and this name that is on the card or page already.
fn same(connection: &Connection, target: &Target, upload: &Upload) -> Result<Option<String>> {
    let (card, page) = target.ids();
    Ok(connection
        .query_row(
            "SELECT id FROM attachments
             WHERE (card_id = ?1 OR page_id = ?2) AND sha256 = ?3 AND name = ?4",
            (card, page, &upload.sha256, &upload.name),
            |row| row.get(0),
        )
        .optional()?)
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
    let there = app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Member)?;
        let target = Target::find(connection, &access, owner)?;
        if let Some(id) = same(connection, &target, upload)? {
            return find(connection, &access, &id).map(Some);
        }
        check_room(connection, app, &access, upload.bytes.len() as u64)?;
        Ok(None)
    })?;
    if let Some(there) = there {
        return Ok(there);
    }
    let stored = store(app, actor, slug, upload)?;
    let result = app.write(|tx| {
        let (access, target) = open(tx, actor, slug, owner)?;
        attach_in(tx, app, &access, &target, &stored)
    });
    settle(app, &[stored], &result, |attached, id| {
        attached.file.id == id
    });
    result
}

/// Attaches to a card in the transaction of a comment that shows it.
pub(super) fn attach_to_card(
    tx: &WriteTx,
    app: &App,
    access: &Access,
    card: &Card,
    stored: &Stored,
) -> Result<Attachment> {
    attach_in(tx, app, access, &Target::Card(card.clone().into()), stored)
}

fn attach_in(
    tx: &WriteTx,
    app: &App,
    access: &Access,
    target: &Target,
    stored: &Stored,
) -> Result<Attachment> {
    let upload = stored.upload;
    if stored.workspace_id != access.workspace.id {
        return Err(Error::NotFound("workspace"));
    }
    let author = access
        .actor
        .id()
        .ok_or_else(|| Error::Forbidden("a file has an author".into()))?;
    if let Some(id) = same(tx, target, upload)? {
        return find(tx, access, &id);
    }
    let (card, page) = target.ids();
    // It is no longer one of those that wait, which `check_room` counts.
    cleaning::end(tx, &stored.id)?;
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
    let image = upload.image.as_ref();
    let thumbnail = image.and_then(|image| image.thumbnail.as_ref());
    tx.execute(
        "INSERT INTO attachments (id, workspace_id, card_id, page_id, name, type, size, sha256, width,
                                  height, thumbnail, author_kind, author_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        (
            &stored.id,
            &access.workspace.id,
            card,
            page,
            &upload.name,
            upload.kind,
            upload.bytes.len() as i64,
            &upload.sha256,
            image.map(|image| image.width),
            image.map(|image| image.height),
            thumbnail.map(|(kind, _)| *kind),
            access.actor.kind(),
            author,
            Timestamp::now(),
        ),
    )?;
    let attachment = find(tx, access, &stored.id)?;
    index(tx, access, &stored.id, &upload.name)?;
    target.record(tx, access, "file_attached", &attachment.file)?;
    Ok(attachment)
}

/// Removes the file. Its bytes are deleted later, by `cleaning`.
pub fn remove(app: &App, actor: &Actor, slug: &str, id: &str) -> Result<()> {
    app.write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Member)?;
        let found = find(tx, &access, id)?;
        let owner = match (found.card, found.page) {
            (Some(card), _) => Owner::Card(card),
            (None, page) => Owner::Page(page.unwrap_or_default()),
        };
        let (access, target) = open(tx, actor, slug, &owner)?;
        tx.execute("DELETE FROM attachments WHERE id = ?1", [id])?;
        cleaning::queue(tx, app, &access.workspace.id, id, found.file.size)?;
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

/// The bytes of a file: all of them, or from the first to the last of `range`, which it has.
pub fn content(
    app: &App,
    actor: &Actor,
    slug: &str,
    id: &str,
    range: Option<(u64, u64)>,
) -> Result<Vec<u8>> {
    let key = app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        find(connection, &access, id)?;
        Ok(key(&access.workspace.id, id))
    })?;
    app.store().get(&key, range).map_err(store_error)
}

/// The type of the small copy of an image, and where it is.
fn find_thumbnail(app: &App, actor: &Actor, slug: &str, id: &str) -> Result<(String, String)> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        find(connection, &access, id)?;
        let sql = "SELECT thumbnail FROM attachments WHERE id = ?1";
        let kind: Option<String> = connection.query_row(sql, [id], |row| row.get(0))?;
        let kind = kind.ok_or(Error::NotFound("thumbnail"))?;
        Ok((kind, thumbnail_key(&access.workspace.id, id)))
    })
}

/// The type of the small copy of an image, for who may see it. Does not ask the store.
pub fn thumbnail_type(app: &App, actor: &Actor, slug: &str, id: &str) -> Result<String> {
    find_thumbnail(app, actor, slug, id).map(|(kind, _)| kind)
}

/// The small copy of an image: its type and bytes.
pub fn thumbnail(app: &App, actor: &Actor, slug: &str, id: &str) -> Result<(String, Vec<u8>)> {
    let (kind, key) = find_thumbnail(app, actor, slug, id)?;
    let bytes = app.store().get(&key, None).map_err(store_error)?;
    Ok((kind, bytes))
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
    use super::*;
    use crate::Config;
    use crate::service::board::cards::NewCard;
    use crate::service::{users, workspaces};

    #[test]
    fn an_upload_under_way_is_not_deleted_and_one_given_up_is_not_attached() {
        let folder = tempfile::tempdir().unwrap();
        // The settings that keep the least.
        let app = App::open(Config {
            keep_removed_days: 0,
            ..Config::new(folder.path().join("a.db"))
        })
        .unwrap();
        let new = users::NewUser {
            username: "ana".into(),
            display_name: None,
            password: "correct horse battery".into(),
            is_admin: true,
        };
        let ana = Actor::user(users::create(&app, &Actor::System, new).unwrap().id);
        workspaces::create(&app, &ana, "casa", "Casa", crate::Language::English).unwrap();
        let card = NewCard {
            title: "Login".into(),
            ..NewCard::default()
        };
        let owner = Owner::Card(cards::create(&app, &ana, "casa", card).unwrap().key);
        let upload = Upload::new("a.txt", b"abc".to_vec()).unwrap();
        let attach = |stored: &Stored| {
            app.write(|tx| {
                let (access, target) = open(tx, &ana, "casa", &owner)?;
                attach_in(tx, &app, &access, &target, stored)
            })
        };

        let stored = store(&app, &ana, "casa", &upload).unwrap();
        for now in [false, true] {
            assert_eq!(cleaning::delete_due(&app, now).unwrap(), 0);
        }
        let attached = attach(&stored).unwrap();
        let content = content(&app, &ana, "casa", &attached.file.id, None);
        assert_eq!(content.unwrap(), b"abc");

        // One that is far too old goes, and then its row is refused: it would have no bytes.
        let upload = Upload::new("b.txt", b"abc".to_vec()).unwrap();
        let stored = store(&app, &ana, "casa", &upload).unwrap();
        let sql = "UPDATE unattached_files SET uploading = uploading - 2 * 60 * 60 * 1000";
        app.write(|tx| Ok(tx.execute(sql, [])?)).unwrap();
        assert_eq!(cleaning::delete_due(&app, false).unwrap(), 1);
        assert_eq!(attach(&stored).unwrap_err().code(), "conflict");
        assert_eq!(app.store().list(&stored.workspace_id).unwrap().len(), 1);
    }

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
