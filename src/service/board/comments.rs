//! Comments on cards, in markdown. A comment is edited by its author only, and never deleted.

use std::collections::HashMap;
use std::ops::Range;

use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use rusqlite::{Connection, OptionalExtension, Row};
use serde::Serialize;
use serde_json::json;

use super::cards::Card;
use super::mentions::{self, Source, Where};
use super::{Person, cards, change};
use crate::db::WriteTx;
use crate::page::{self, Page, PageRequest};
use crate::service::access::{Access, Actor, Role};
use crate::service::attachments::{self, FileRef, Owner, SCHEME, Upload};
use crate::service::search::{Entry, Snippet};
use crate::service::wiki::formulas::escaped;
use crate::service::wiki::text::OPTIONS;
use crate::service::{new_id, query_all};
use crate::time::Timestamp;
use crate::{App, Error, Result};

const BODY_MAX: usize = 20_000;
const OPENING_MAX: usize = 140;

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
    SELECT cc.id, cc.author_kind, cc.author_id, a.name,
           cc.body, cc.created_at, cc.edited_at
    FROM card_comments cc JOIN actors a ON a.id = cc.author_id";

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

pub(in crate::service) fn check_body(body: String) -> Result<String> {
    let body = cards::check_markdown("body", body, BODY_MAX)?;
    if body.trim().is_empty() {
        return Err(Error::invalid("body", "must not be empty"));
    }
    Ok(body)
}

/// Puts the comment in the search index, where it finds its card. By itself, so that a comment costs the
/// same whatever was said before it.
fn index(tx: &WriteTx, access: &Access, id: &str, body: &str) -> Result<()> {
    let entry = Entry {
        kind: "comment",
        subject_id: id,
        title: "",
        body,
    };
    tx.index(access, entry)
}

fn source<'a>(card: &'a Card, id: &'a str) -> Source<'a> {
    Source {
        kind: "comment",
        id,
        place: Where::Card(card),
    }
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
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let card = cards::find(connection, access, card)?;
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

/// The cursor of the page of `list` that has this comment, for who follows the pages of `limit` from the
/// latest one. None: it is on that one.
pub fn cursor_to(
    app: &App,
    actor: &Actor,
    slug: &str,
    card: &str,
    comment: &str,
    limit: usize,
) -> Result<Option<String>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let card = cards::find(connection, access, card)?;
        let comment = find(connection, &card.id, comment)?;
        let newer: i64 = connection.query_row(
            "SELECT count(*) FROM card_comments WHERE card_id = ?1 AND id > ?2",
            (&card.id, &comment.id),
            |row| row.get(0),
        )?;
        let limit = limit as i64;
        let before = newer / limit * limit;
        if before == 0 {
            return Ok(None);
        }
        let last: String = connection.query_row(
            "SELECT id FROM card_comments WHERE card_id = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2",
            (&card.id, before - 1),
            |row| row.get(0),
        )?;
        Ok(Some(page::cursor(&last)))
    })
}

/// How the comments with these ids begin, on cards and on frames, as they are now, by id. One query however many they are.
/// The ones of other workspaces, or with nothing to read, are left out.
pub fn openings(
    app: &App,
    actor: &Actor,
    slug: &str,
    ids: &[&str],
) -> Result<HashMap<String, Snippet>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = query_all(
            connection,
            "SELECT cc.id, substr(cc.body, 1, 2000)
             FROM card_comments cc JOIN cards c ON c.id = cc.card_id
             WHERE c.project_id = ?1 AND cc.id IN (SELECT value FROM json_each(?2))
             UNION ALL
             SELECT id, substr(body, 1, 2000) FROM frame_comments WHERE id IN (SELECT value FROM json_each(?2))",
            (access.workspace_id(), json!(ids).to_string()),
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )?;
        let openings = rows
            .into_iter()
            .map(|(id, body)| (id, opening(&body)))
            .filter(|(_, line)| !line.pieces().is_empty());
        Ok(openings.collect())
    })
}

/// The first line of a markdown text that says something, without its marks, cut near `OPENING_MAX`.
fn opening(body: &str) -> Snippet {
    let mut line = String::new();
    // Where its code is.
    let mut typed = Vec::new();
    let mut in_block = false;
    for event in Parser::new_ext(&escaped(body, OPTIONS).text, OPTIONS) {
        match event {
            Event::Start(Tag::CodeBlock(_)) => {
                in_block = true;
                continue;
            }
            Event::Text(ref text) | Event::Code(ref text) => {
                let ends = text.trim_start().contains('\n');
                let start = line.len();
                line.push_str(if ends {
                    text.trim_start().lines().next().unwrap_or("")
                } else {
                    text
                });
                if in_block || matches!(event, Event::Code(_)) {
                    typed.push(start..line.len());
                }
                if !ends {
                    continue;
                }
            }
            Event::SoftBreak | Event::HardBreak => {}
            Event::End(
                TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Link
                | TagEnd::Image,
            ) => continue,
            Event::End(_) => in_block = false,
            _ => continue,
        }
        if !line.trim().is_empty() {
            break;
        }
    }
    let start = line.len() - line.trim_start().len();
    let line = line.trim();
    let mut shown = line.to_owned();
    if let Some((end, _)) = line.char_indices().nth(OPENING_MAX) {
        // Between words, unless the last one is so long that little would be left.
        let cut = &line[..end];
        let cut = match cut.rfind(' ') {
            Some(space) if space > end / 2 => &cut[..space],
            _ => cut,
        };
        shown.truncate(cut.trim_end_matches([' ', ',', '.', ':', ';']).len());
    }
    let cut = shown.len();
    let typed = typed.into_iter().map(|code: Range<usize>| {
        code.start.saturating_sub(start).min(cut)..code.end.saturating_sub(start).min(cut)
    });
    let typed: Vec<_> = typed.filter(|code| !code.is_empty()).collect();
    if cut < line.len() {
        shown.push('…');
    }
    Snippet::beginning(&shown, &typed)
}

pub fn create(app: &App, actor: &Actor, slug: &str, card: &str, body: String) -> Result<Comment> {
    write(app, actor, slug, card, body, &[], None)
}

/// In milliseconds. Whoever clicks twice does it at once; whoever says the same again, later, means it.
const SENT_AGAIN: i64 = 10_000;

/// A comment as a form sends it, and the images it shows, which are attached to the card and come after its
/// text: all of it or nothing. A form can be sent twice, by a double click: then this is the comment that is there.
pub fn create_from_form(
    app: &App,
    actor: &Actor,
    slug: &str,
    card: &str,
    body: String,
    images: &[Upload],
) -> Result<Comment> {
    write(app, actor, slug, card, body, images, Some(SENT_AGAIN))
}

/// `again` is for how long the same comment is the one that is there, not another.
fn write(
    app: &App,
    actor: &Actor,
    slug: &str,
    card: &str,
    mut body: String,
    images: &[Upload],
    again: Option<i64>,
) -> Result<Comment> {
    let mut stored = Vec::new();
    if !images.is_empty() {
        // Before anything is stored, whether it is worth it.
        attachments::check(app, actor, slug, &Owner::Card(card.to_owned()), 0)?;
    }
    for image in images {
        // A program is told to be one, and counted, whatever it was called.
        attachments::check_kind(app, image)?;
        if image.image.is_none() {
            let message = "a comment takes PNG, JPEG, WebP and GIF images";
            return Err(Error::invalid("images", message));
        }
    }
    for image in images {
        match attachments::store(app, actor, slug, image) {
            Ok(image) => stored.push(image),
            Err(error) => {
                attachments::take_back(app, stored.iter());
                return Err(error);
            }
        }
    }
    let mut used = Vec::new();
    let result = change(app, actor, slug, |tx, access| {
        let author = actor
            .id()
            .ok_or_else(|| Error::Forbidden("a comment has an author".into()))?;
        let card = cards::find(tx, access, card)?;
        for image in &stored {
            let FileRef { id, name, .. } =
                attachments::attach_to_card(tx, app, access, &card, image)?.file;
            used.push(id.clone());
            let break_ = if body.trim().is_empty() { "" } else { "\n\n" };
            body += &format!("{break_}![{}]({SCHEME}{id})", text_of_link(&name));
        }
        let body = check_body(body)?;
        let now = Timestamp::now();
        if let Some(again) = again {
            // The same images are the files that the card has already, so the texts are the same, too.
            let there: Option<String> = tx
                .query_row(
                    "SELECT id FROM card_comments WHERE card_id = ?1 AND author_kind = ?2 AND author_id = ?3
                         AND body = ?4 AND edited_at IS NULL AND created_at > ?5",
                    (&card.id, actor.kind(), author, &body, now.0 - again),
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(id) = there {
                return find(tx, &card.id, &id);
            }
        }
        let id = new_id();
        tx.execute(
            "INSERT INTO card_comments (id, card_id, author_kind, author_id, body, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            (&id, &card.id, actor.kind(), author, &body, now),
        )?;
        index(tx, access, &id, &body)?;
        card.record(tx, access, "commented", json!({ "comment_id": id }))?;
        mentions::write(tx, access, &source(&card, &id), "", &body)?;
        find(tx, &card.id, &id)
    });
    attachments::settle(app, &stored, &result, |_, id| {
        used.iter().any(|used| used == id)
    });
    result
}

/// The comment, if the actor may edit it: its author, while a member.
fn find_own(
    connection: &Connection,
    access: &Access,
    actor: &Actor,
    card: &str,
    id: &str,
) -> Result<(Card, Comment)> {
    let card = cards::find(connection, access, card)?;
    let comment = find(connection, &card.id, id)?;
    if (actor.kind(), actor.id()) != (&*comment.author.kind, Some(&*comment.author.id)) {
        return Err(Error::Forbidden("only its author edits a comment".into()));
    }
    Ok((card, comment))
}

/// A comment to edit, and its card. Refused to whoever `edit` would refuse.
pub fn get_own(
    app: &App,
    actor: &Actor,
    slug: &str,
    card: &str,
    comment: &str,
) -> Result<(Card, Comment)> {
    app.read(actor, slug, Role::Member, |connection, access| {
        find_own(connection, access, actor, card, comment)
    })
}

pub fn edit(
    app: &App,
    actor: &Actor,
    slug: &str,
    card: &str,
    comment: &str,
    body: String,
) -> Result<Comment> {
    change(app, actor, slug, |tx, access| {
        let (card, comment) = find_own(tx, access, actor, card, comment)?;
        let body = check_body(body)?;
        if body == comment.body {
            return Ok(comment);
        }
        tx.execute(
            "UPDATE card_comments SET body = ?1, edited_at = ?2 WHERE id = ?3",
            (&body, Timestamp::now(), &comment.id),
        )?;
        index(tx, access, &comment.id, &body)?;
        card.record(
            tx,
            access,
            "comment_edited",
            json!({ "comment_id": comment.id }),
        )?;
        let source = source(&card, &comment.id);
        mentions::write(tx, access, &source, &comment.body, &body)?;
        find(tx, &card.id, &comment.id)
    })
}

#[cfg(test)]
mod tests {
    use super::Snippet;

    fn opening(body: &str) -> String {
        text_of(&super::opening(body))
    }

    fn text_of(line: &Snippet) -> String {
        line.pieces().iter().map(|it| it.text.as_str()).collect()
    }

    /// Code is read from left to right in a line that is not.
    #[test]
    fn an_opening_knows_its_code() {
        let code = |body: &str| -> Vec<String> {
            let line = super::opening(body);
            let typed = line.pieces().iter().filter(|it| it.typed);
            typed.map(|it| it.text.clone()).collect()
        };
        assert_eq!(code("  استدعِ `total()` ثم **`b()`**"), ["total()", "b()"]);
        assert_eq!(code("```sh\ncargo test\ncargo fmt\n```"), ["cargo test"]);
        assert_eq!(code("- first\n\n`later`"), [""; 0]);
        // Cut in the middle of it.
        let long = code(&format!("`{}`", "é".repeat(300)));
        assert_eq!(long, ["é".repeat(140)]);
        assert_eq!(code(&format!("{} `late()`", "ação ".repeat(60))), [""; 0]);
    }

    #[test]
    fn the_opening_is_the_first_line_in_plain_text() {
        for (body, line) in [
            ("Done.", "Done."),
            ("\n\n## The **result**\n\nIt works", "The result"),
            (
                "See `a.rs` and [the docs](https://x.y)\nthen more",
                "See a.rs and the docs",
            ),
            ("- [ ] first\n- second", "first"),
            ("```sh\ncargo test\ncargo fmt\n```", "cargo test"),
            ("| a | b |\n|---|---|\n| c | d |", "a"),
            ("<!-- note -->\n\n***\n\nafter", "after"),
            ("***", ""),
        ] {
            assert_eq!(opening(body), line, "{body}");
        }
    }

    #[test]
    fn a_long_opening_is_cut_between_words() {
        let cut = opening(&"ação ".repeat(60));
        assert!(
            cut.ends_with("ação…") && cut.chars().count() <= 141,
            "{cut}"
        );
        assert_eq!(opening(&"é".repeat(300)), format!("{}…", "é".repeat(140)));
        assert_eq!(opening(&"é".repeat(140)), "é".repeat(140));
    }
}
