//! The frames of canvases linked to cards, many to many, on purpose: what `pages` is for pages, by the same rules.

use rusqlite::Connection;
use serde_json::json;

use super::cards::{Card, LINKED_FROM_MAX, LINKS_MAX, Link, find, touch};
use super::change;
use super::pages::link_from_row;
use crate::db::WriteTx;
use crate::service::access::{Access, Actor};
use crate::service::canvas::frames::{self, FrameRef};
use crate::service::query_all;
use crate::{App, Error, Result};

/// Links the frame to the card. Nothing happens if it is already.
pub fn link(app: &App, actor: &Actor, slug: &str, card: &str, frame: &str) -> Result<Card> {
    change(app, actor, slug, |tx, access| {
        let card = find(tx, access, card)?;
        let frame = frames::find(tx, access, frame)?;
        if card.frames.iter().any(|linked| linked.id == frame.id) {
            return Ok(card);
        }
        frame.must_be_active()?;
        add(tx, access, &card, &(&frame).into())
    })
}

pub fn unlink(app: &App, actor: &Actor, slug: &str, card: &str, frame: &str) -> Result<Card> {
    change(app, actor, slug, |tx, access| {
        let card = find(tx, access, card)?;
        let frame = FrameRef::from(&frames::find(tx, access, frame)?);
        if !card.frames.iter().any(|linked| linked.id == frame.id) {
            return Err(Error::NotFound("link"));
        }
        tx.execute(
            "DELETE FROM card_frames WHERE card_id = ?1 AND frame_id = ?2",
            (&card.id, &frame.id),
        )?;
        changed(tx, access, &card, &frame, "frame_unlinked")
    })
}

/// Links a frame that was just made, in the transaction that made it.
pub(in crate::service) fn link_new(
    tx: &WriteTx,
    access: &Access,
    card: &str,
    frame: &FrameRef,
) -> Result<()> {
    super::claims::log_expired_in(tx, access.workspace_id())?;
    let card = find(tx, access, card).map_err(|error| match error {
        Error::NotFound(_) => Error::invalid("card", "no such card"),
        other => other,
    })?;
    add(tx, access, &card, frame).map(drop)
}

fn add(tx: &WriteTx, access: &Access, card: &Card, frame: &FrameRef) -> Result<Card> {
    let of_frame: i64 = tx.query_row(
        "SELECT count(*) FROM card_frames WHERE frame_id = ?1",
        [&frame.id],
        |row| row.get(0),
    )?;
    if card.frames.len() >= LINKS_MAX || of_frame >= LINKED_FROM_MAX as i64 {
        return Err(Error::Conflict(format!(
            "a card can have at most {LINKS_MAX} frames, and a frame {LINKED_FROM_MAX} cards"
        )));
    }
    tx.execute(
        "INSERT INTO card_frames (card_id, frame_id) VALUES (?1, ?2)",
        (&card.id, &frame.id),
    )?;
    changed(tx, access, card, frame, "frame_linked")
}

fn changed(
    tx: &WriteTx,
    access: &Access,
    card: &Card,
    frame: &FrameRef,
    verb: &str,
) -> Result<Card> {
    let frame = json!({ "id": frame.id, "title": frame.title, "canvas": frame.canvas });
    card.record(tx, access, verb, json!({ "frame": frame }))?;
    touch(tx, &card.id, false)?;
    find(tx, access, &card.id)
}

/// The cards of a frame, in the order they were created.
pub(in crate::service) fn cards_of(connection: &Connection, frame_id: &str) -> Result<Vec<Link>> {
    query_all(
        connection,
        "SELECT c.id, c.key, c.title, col.kind = 'done', c.archived_at IS NOT NULL
         FROM card_frames cf
         JOIN cards c ON c.id = cf.card_id JOIN board_columns col ON col.id = c.column_id
         WHERE cf.frame_id = ?1 ORDER BY c.id",
        [frame_id],
        link_from_row,
    )
}
