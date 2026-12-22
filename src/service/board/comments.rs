//! Comments on cards, in markdown. A comment is edited by its author only, and never deleted.

use rusqlite::{Connection, OptionalExtension, Row};
use serde::Serialize;
use serde_json::json;

use super::{Person, cards, open};
use crate::page::{Page, PageRequest};
use crate::service::access::{Access, Actor, Role};
use crate::service::attachments::{self, FileRef, Owner, SCHEME, Upload};
use crate::service::{new_id, query_all};
use crate::time::Timestamp;
use crate::{App, Error, Result};

const BODY_MAX: usize = 20_000;

#[derive(Debug, Clone, Serialize)]
pub struct Comment {
    pub id: String,
    pub author: Person,
    /// Markdown.
    pub body: String,
    pub created_at: Timestamp,
    pub edited_at: Option<Timestamp>,
}

const SELECT: &str = "
    SELECT cc.id, cc.author_kind, cc.author_id, coalesce(u.display_name, a.name),
           cc.body, cc.created_at, cc.edited_at
    FROM card_comments cc
    LEFT JOIN users u ON cc.author_kind = 'user' AND u.id = cc.author_id
    LEFT JOIN agents a ON cc.author_kind = 'agent' AND a.id = cc.author_id";

fn from_row(row: &Row) -> rusqlite::Result<Comment> {
    Ok(Comment {
        id: row.get(0)?,
        author: Person {
            kind: row.get(1)?,
            id: row.get(2)?,
            name: row.get(3)?,
        },
        body: row.get(4)?,
        created_at: row.get(5)?,
        edited_at: row.get(6)?,
    })
}

fn find(connection: &Connection, card_id: &str, id: &str) -> Result<Comment> {
    connection
        .query_row(
            &format!("{SELECT} WHERE cc.card_id = ?1 AND cc.id = ?2"),
            (card_id, id),
            from_row,
        )
        .optional()?
        .ok_or(Error::NotFound("comment"))
}

fn check_body(body: String) -> Result<String> {
    if body.trim().is_empty() {
        return Err(Error::invalid("body", "must not be empty"));
    }
    cards::check_markdown("body", body, BODY_MAX)
}

/// A name as the text of a link, where markdown would see marks in it.
fn text_of_link(name: &str) -> String {
    let mark = |c: char| c.is_ascii_punctuation() && !matches!(c, '.' | '-' | ',');
    let mut text = String::new();
    for c in name.chars() {
        if mark(c) {
            text.push('\\');
        }
        text.push(c);
    }
    text
}

/// Newest first.
pub fn list(
    app: &App,
    actor: &Actor,
    slug: &str,
    card: &str,
    page: &PageRequest,
) -> Result<Page<Comment>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let card = cards::find(connection, &access, card)?;
        let rows = query_all(
            connection,
            &format!(
                "{SELECT} WHERE cc.card_id = ?1 AND (?2 IS NULL OR cc.id < ?2)
                 ORDER BY cc.id DESC LIMIT ?3"
            ),
            (&card.id, page.after::<String>()?, page.fetch()),
            from_row,
        )?;
        Ok(Page::build(rows, page, |comment| comment.id.clone()))
    })
}

pub fn create(app: &App, actor: &Actor, slug: &str, card: &str, body: String) -> Result<Comment> {
    create_with_images(app, actor, slug, card, body, &[])
}

/// A comment and the images it shows, which are attached to the card and come after its text: all of
/// it or nothing.
pub fn create_with_images(
    app: &App,
    actor: &Actor,
    slug: &str,
    card: &str,
    mut body: String,
    images: &[Upload],
) -> Result<Comment> {
    let mut stored = Vec::new();
    if !images.is_empty() {
        // Before anything is stored, whether it is worth it.
        attachments::check(app, actor, slug, &Owner::Card(card.to_owned()), 0)?;
    }
    for image in images {
        if image.image.is_none() {
            let message = "a comment takes PNG, JPEG, WebP and GIF images";
            return Err(Error::invalid("images", message));
        }
    }
    for image in images {
        match attachments::store(app, actor, slug, image) {
            Ok(image) => stored.push(image),
            Err(error) => {
                let failed = Err::<(), _>(error);
                attachments::settle(app, &stored, &failed, |(), _| false);
                return Err(failed.unwrap_err());
            }
        }
    }
    let mut used = Vec::new();
    let result = app.write(|tx| {
        let access = open(tx, actor, slug)?;
        let author = actor
            .id()
            .ok_or_else(|| Error::Forbidden("a comment has an author".into()))?;
        let card = cards::find(tx, &access, card)?;
        for image in &stored {
            let FileRef { id, name, .. } =
                attachments::attach_to_card(tx, app, &access, &card, image)?.file;
            used.push(id.clone());
            let break_ = if body.trim().is_empty() { "" } else { "\n\n" };
            body += &format!("{break_}![{}]({SCHEME}{id})", text_of_link(&name));
        }
        let body = check_body(body)?;
        let id = new_id();
        tx.execute(
            "INSERT INTO card_comments (id, card_id, author_kind, author_id, body, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            (&id, &card.id, actor.kind(), author, body, Timestamp::now()),
        )?;
        cards::index(tx, &access, &card)?;
        card.record(tx, &access, "commented", json!({ "comment_id": id }))?;
        find(tx, &card.id, &id)
    });
    attachments::settle(app, &stored, &result, |_, id| {
        used.iter().any(|used| used == id)
    });
    result
}

pub fn edit(
    app: &App,
    actor: &Actor,
    slug: &str,
    card: &str,
    comment: &str,
    body: String,
) -> Result<Comment> {
    app.write(|tx| {
        let access = open(tx, actor, slug)?;
        let card = cards::find(tx, &access, card)?;
        let comment = find(tx, &card.id, comment)?;
        if (actor.kind(), actor.id()) != (&*comment.author.kind, Some(&*comment.author.id)) {
            return Err(Error::Forbidden("only its author edits a comment".into()));
        }
        let body = check_body(body)?;
        if body == comment.body {
            return Ok(comment);
        }
        tx.execute(
            "UPDATE card_comments SET body = ?1, edited_at = ?2 WHERE id = ?3",
            (body, Timestamp::now(), &comment.id),
        )?;
        cards::index(tx, &access, &card)?;
        card.record(
            tx,
            &access,
            "comment_edited",
            json!({ "comment_id": comment.id }),
        )?;
        find(tx, &card.id, &comment.id)
    })
}
