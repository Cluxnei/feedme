//! The pages linked to cards, many to many. Such a link is made on purpose, and has nothing to do with
//! the `[[links]]` in a text.
//!
//! - An event of the card tells of it, as one does of a blocker. The page is as it was, and gets none.
//! - A claim does not restrict it, as it does not restrict comments: the pages are what is known about
//!   the work, not what the work is.
//! - Archiving either end keeps the link, and the other end shows it as archived. An archived page
//!   takes no new link, being read-only, but may lose one.

use rusqlite::{Connection, Row};
use serde_json::json;

use super::cards::{Card, LINKED_FROM_MAX, LINKS_MAX, Link, find, touch};
use super::open;
use crate::db::WriteTx;
use crate::service::access::{Access, Actor};
use crate::service::query_all;
use crate::service::wiki::{self, PageRef};
use crate::{App, Error, Result};

/// Links the page to the card. Nothing happens if it is already.
pub fn link(app: &App, actor: &Actor, slug: &str, card: &str, page: &str) -> Result<Card> {
    app.write(|tx| {
        let access = open(tx, actor, slug)?;
        let card = find(tx, &access, card)?;
        let page = wiki::find_ref(tx, &access, page)?;
        if card.pages.iter().any(|linked| linked.id == page.id) {
            return Ok(card);
        }
        if page.archived {
            return Err(Error::Conflict(
                "this page is archived: unarchive it first".into(),
            ));
        }
        add(tx, &access, &card, &page)
    })
}

pub fn unlink(app: &App, actor: &Actor, slug: &str, card: &str, page: &str) -> Result<Card> {
    app.write(|tx| {
        let access = open(tx, actor, slug)?;
        let card = find(tx, &access, card)?;
        let page = wiki::find_ref(tx, &access, page)?;
        if !card.pages.iter().any(|linked| linked.id == page.id) {
            return Err(Error::NotFound("link"));
        }
        tx.execute(
            "DELETE FROM card_pages WHERE card_id = ?1 AND page_id = ?2",
            (&card.id, &page.id),
        )?;
        changed(tx, &access, &card, &page, "page_unlinked")
    })
}

/// Links a page that was just made, in the transaction that made it.
pub(in crate::service) fn link_new(
    tx: &WriteTx,
    access: &Access,
    card: &str,
    page: &PageRef,
) -> Result<()> {
    super::claims::log_expired_in(tx, Some(&access.workspace.id))?;
    let card = find(tx, access, card).map_err(|error| match error {
        Error::NotFound(_) => Error::invalid("card", "no such card"),
        other => other,
    })?;
    add(tx, access, &card, page).map(drop)
}

fn add(tx: &WriteTx, access: &Access, card: &Card, page: &PageRef) -> Result<Card> {
    let of_page: i64 = tx.query_row(
        "SELECT count(*) FROM card_pages WHERE page_id = ?1",
        [&page.id],
        |row| row.get(0),
    )?;
    if card.pages.len() >= LINKS_MAX || of_page >= LINKED_FROM_MAX as i64 {
        return Err(Error::Conflict(format!(
            "a card can have at most {LINKS_MAX} pages, and a page {LINKED_FROM_MAX} cards"
        )));
    }
    tx.execute(
        "INSERT INTO card_pages (card_id, page_id) VALUES (?1, ?2)",
        (&card.id, &page.id),
    )?;
    changed(tx, access, card, page, "page_linked")
}

fn changed(tx: &WriteTx, access: &Access, card: &Card, page: &PageRef, verb: &str) -> Result<Card> {
    let page = json!({ "id": page.id, "slug": page.slug, "title": page.title });
    card.record(tx, access, verb, json!({ "page": page }))?;
    touch(tx, &card.id, false)?;
    find(tx, access, &card.id)
}

/// The cards of a page, in the order they were created.
pub(in crate::service) fn cards_of(connection: &Connection, page_id: &str) -> Result<Vec<Link>> {
    query_all(
        connection,
        "SELECT c.id, c.key, c.title, col.kind = 'done', c.archived_at IS NOT NULL
         FROM card_pages cp
         JOIN cards c ON c.id = cp.card_id JOIN board_columns col ON col.id = c.column_id
         WHERE cp.page_id = ?1 ORDER BY c.id",
        [page_id],
        |row: &Row| {
            Ok(Link {
                id: row.get(0)?,
                key: row.get(1)?,
                title: row.get(2)?,
                done: row.get(3)?,
                archived: row.get(4)?,
            })
        },
    )
}
