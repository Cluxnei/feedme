//! Cards cited by their keys (`FM-12`) in a card's description, a comment (on a card or a frame) or a page.
//!
//! - A mention is what a text says. It is neither a link that somebody chose (`pages`) nor a blocker, and
//!   changes nothing about the card that is cited, not even when it was updated.
//! - The table has the keys as they are written, of this workspace alone, so that a text may cite a card that
//!   is made after it. Whoever writes a text calls `write` in the same transaction.
//! - What is archived does not count while it is, and a card does not mention itself.
//! - The card that is cited gets one event for each text that cites it. The feed of the workspace leaves
//!   them out (`events::list`): it already tells of the text.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::Duration;

use pulldown_cmark::{Event, Parser, Tag, TagEnd, TextMergeStream};
use rusqlite::{Connection, Row};
use serde::Serialize;
use serde_json::{Value, json};

use super::Kind;
use super::cards::{self, Link};
use crate::db::WriteTx;
use crate::page::{Page, PageRequest};
use crate::service::access::{Access, Actor, Role};
use crate::service::canvas::frames::{Frame, FrameRef};
use crate::service::events::{self, NewEvent};
use crate::service::projects::{frame_archived_at, page_archived_at};
use crate::service::query_all;
use crate::service::upkeep;
use crate::service::wiki::{PageRef, text::OPTIONS};
use crate::time::Timestamp;
use crate::{App, Result};

/// The most different keys that count in one text. The ones after them stay text.
const KEYS_MAX: usize = 1000;

// ---- In a text ----

/// Where the keys are in a piece of plain text: a prefix as `boards::set_card_prefix` takes it, a hyphen and
/// a number. Not inside a word, a file's name or an address.
pub fn keys_in(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    for word in text.split_inclusive(char::is_whitespace) {
        let start = at;
        at += word.len();
        if word.contains("://") || word.contains('@') || word.starts_with("www.") {
            continue;
        }
        for (hyphen, _) in word.match_indices('-') {
            if let Some(key) = key_around(word, hyphen) {
                found.push(start + key.start..start + key.end);
            }
        }
    }
    found
}

fn key_around(word: &str, hyphen: usize) -> Option<Range<usize>> {
    let (before, after) = (&word[..hyphen], &word[hyphen + 1..]);
    let prefix = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit();
    let start = before.trim_end_matches(prefix).len();
    let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let well_made = before[start..].starts_with(|c: char| c.is_ascii_uppercase())
        && hyphen - start <= 6
        && (1..=18).contains(&digits)
        && !after.starts_with('0');
    let mut next = after[digits..].chars();
    let goes_on = match next.next() {
        Some('-' | '.') => next.next().is_some_and(|c| in_word(c) || c == '_'),
        Some(c) => in_word(c) || c == '_',
        None => false,
    };
    let continues = before[..start].ends_with(|c| in_word(c) || matches!(c, '_' | '-' | '.'));
    (well_made && !goes_on && !continues).then(|| start..hyphen + 1 + digits)
}

/// Whether a key beside it would be part of a word. Not in the scripts that put no spaces between words, or that
/// join particles to what is before them.
fn in_word(c: char) -> bool {
    c.is_alphanumeric() && (c < '\u{e00}' || ('\u{1e00}'..'\u{2000}').contains(&c))
}

/// The keys that a markdown text cites, each once, in order. `ui::markdown` links the same ones: the text of a
/// link or an image, and code, have none.
pub fn cited(body: &str) -> Vec<String> {
    let (mut keys, mut seen) = (Vec::new(), HashSet::new());
    let mut inside = 0;
    let read = crate::service::wiki::formulas::escaped(body, OPTIONS);
    for event in TextMergeStream::new(Parser::new_ext(&read.text, OPTIONS)) {
        match event {
            Event::Start(Tag::Link { .. } | Tag::Image { .. } | Tag::CodeBlock(_)) => inside += 1,
            Event::End(TagEnd::Link | TagEnd::Image | TagEnd::CodeBlock) => inside -= 1,
            Event::Text(text) if inside == 0 => {
                for key in keys_in(&text) {
                    let key = &text[key];
                    if !seen.contains(key) {
                        if keys.len() == KEYS_MAX {
                            return keys;
                        }
                        seen.insert(key.to_owned());
                        keys.push(key.to_owned());
                    }
                }
            }
            _ => {}
        }
    }
    keys
}

/// A card that a text cites, as it is now.
#[derive(Debug)]
pub struct Cited {
    pub key: String,
    pub title: String,
    /// Its column's name.
    pub column: String,
    pub done: bool,
    pub archived: bool,
}

/// `CROSS JOIN` is how SQLite is told the order: left to itself, it reads every card of the workspace.
const CITED: &str = "
    SELECT c.key, c.title, col.name, col.kind = 'done', c.archived_at IS NOT NULL
    FROM json_each(?2) wanted
    CROSS JOIN cards c ON c.project_id = ?1 AND c.key = wanted.value
    JOIN board_columns col ON col.id = c.column_id";

/// The cards that a text cites, by key. A key without a card is not there.
pub fn cited_cards(
    app: &App,
    actor: &Actor,
    slug: &str,
    body: &str,
) -> Result<HashMap<String, Cited>> {
    let keys = cited(body);
    app.read(actor, slug, Role::Viewer, |connection, access| {
        if keys.is_empty() {
            return Ok(HashMap::new());
        }
        let params = (access.workspace_id(), json!(keys).to_string());
        let cards = query_all(connection, CITED, params, |row| {
            Ok(Cited {
                key: row.get(0)?,
                title: row.get(1)?,
                column: row.get(2)?,
                done: row.get(3)?,
                archived: row.get(4)?,
            })
        })?;
        Ok(cards
            .into_iter()
            .map(|card| (card.key.clone(), card))
            .collect())
    })
}

/// Where a card is, for a list that has its title already.
#[derive(Debug)]
pub struct InColumn {
    pub key: String,
    pub column: String,
    pub kind: Kind,
}

/// The order of `CITED`.
const PLACES: &str = "
    SELECT c.id, c.key, col.name, col.kind
    FROM json_each(?2) wanted
    CROSS JOIN cards c ON c.id = wanted.value AND c.project_id = ?1
    JOIN board_columns col ON col.id = c.column_id";

/// Those of all the `cards`, by their ids, in one query.
pub fn places(
    app: &App,
    actor: &Actor,
    slug: &str,
    cards: &[&str],
) -> Result<HashMap<String, InColumn>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let params = (access.workspace_id(), json!(cards).to_string());
        let places = query_all(connection, PLACES, params, |row| {
            let (key, column, kind) = (row.get(1)?, row.get(2)?, row.get(3)?);
            Ok((row.get(0)?, InColumn { key, column, kind }))
        })?;
        Ok(places.into_iter().collect())
    })
}

// ---- Written with the text ----

/// A text that may cite cards.
pub(in crate::service) struct Source<'a> {
    /// `description`, `comment`, `page` or `frame_comment`.
    pub kind: &'static str,
    /// Of the card, the comment or the page.
    pub id: &'a str,
    /// Where it is read.
    pub place: Where<'a>,
}

pub(in crate::service) enum Where<'a> {
    Card(&'a cards::Card),
    Page {
        id: &'a str,
        slug: &'a str,
        title: &'a str,
    },
    Frame(&'a Frame),
}

impl Where<'_> {
    fn id(&self) -> &str {
        match self {
            Self::Card(card) => &card.id,
            Self::Page { id, .. } => id,
            Self::Frame(frame) => &frame.id,
        }
    }

    /// As events say it.
    fn payload(&self) -> Value {
        match self {
            Self::Card(card) => {
                json!({ "kind": "card", "id": card.id, "key": card.key, "title": card.title })
            }
            Self::Page { id, slug, title } => {
                json!({ "kind": "page", "id": id, "slug": slug, "title": title })
            }
            Self::Frame(Frame {
                id, title, canvas, ..
            }) => {
                json!({ "kind": "frame", "id": id, "title": title, "canvas": canvas.slug })
            }
        }
    }
}

const NEWS: &str = "
    SELECT c.id, c.key, c.title FROM json_each(?2) wanted
    CROSS JOIN cards c ON c.project_id = ?1 AND c.key = wanted.value
    WHERE NOT EXISTS (SELECT 1 FROM events e WHERE e.project_id = ?1 AND e.subject_id = c.id
                      AND e.verb = 'mentioned' AND json_extract(e.payload, '$.source_id') = ?3)";

/// Keeps what a text cites, now that it changed from `before`, empty for a new one. The cards that it did not
/// cite yet are told, unless it cited them some other time.
pub(in crate::service) fn write(
    tx: &WriteTx,
    access: &Access,
    source: &Source,
    before: &str,
    after: &str,
) -> Result<()> {
    let project = access.workspace_id();
    let cites = |text| {
        let mut keys = cited(text);
        if let Where::Card(card) = source.place {
            keys.retain(|key| *key != card.key);
        }
        keys
    };
    let (before, after) = (cites(before), cites(after));
    if !before.is_empty() || !after.is_empty() {
        tx.prepare_cached("DELETE FROM card_mentions WHERE source_id = ?1")?
            .execute([source.id])?;
    }
    if after.is_empty() {
        return Ok(());
    }
    tx.prepare_cached(
        "INSERT INTO card_mentions (project_id, card_key, place_id, source_kind, source_id)
         SELECT ?1, value, ?3, ?4, ?5 FROM json_each(?2)",
    )?
    .execute((
        project,
        json!(after).to_string(),
        source.place.id(),
        source.kind,
        source.id,
    ))?;
    let before: HashSet<String> = before.into_iter().collect();
    let new: Vec<&String> = after.iter().filter(|key| !before.contains(*key)).collect();
    if new.is_empty() {
        return Ok(());
    }
    let news = query_all(
        tx,
        NEWS,
        (project, json!(new).to_string(), source.id),
        |row| Ok([row.get::<_, String>(0)?, row.get(1)?, row.get(2)?]),
    )?;
    for [id, key, title] in &news {
        // Not `tx.record`: who writes made one change, however many cards it cites.
        events::append(
            tx,
            project,
            &access.actor,
            NewEvent {
                verb: "mentioned",
                subject_type: "card",
                subject_id: id,
                payload: json!({
                    "key": key, "title": title, "in": source.place.payload(), "source_id": source.id,
                }),
            },
            Timestamp::now(),
        )?;
    }
    Ok(())
}

// ---- Read ----

/// A card or a page that mentions a card, or a frame with a comment that does.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Mention {
    Card {
        #[serde(flatten)]
        card: Link,
        /// Which of its texts: `description`, `comment`.
        texts: Vec<String>,
    },
    Page(PageRef),
    Frame {
        #[serde(flatten)]
        frame: FrameRef,
        /// The comment on it that does, or the answer to one. The last one, if several do.
        comment_id: String,
    },
}

impl Mention {
    fn id(&self) -> &str {
        match self {
            Self::Card { card, .. } => &card.id,
            Self::Page(page) => &page.id,
            Self::Frame { frame, .. } => &frame.id,
        }
    }
}

/// By place, not by text. The last one is before the cursor, and ids are lowercase.
const OF_CARD: &str = concat!(
    "
    SELECT m.place_id, json_group_array(DISTINCT m.source_kind), c.key, c.title, col.kind = 'done',
           p.slug, v.title, fr.title, cv.slug, max(m.source_id)
    FROM card_mentions m
    LEFT JOIN cards c ON c.id = m.place_id AND c.archived_at IS NULL
    LEFT JOIN board_columns col ON col.id = c.column_id
    LEFT JOIN pages p ON p.id = m.place_id AND ",
    page_archived_at!(),
    " IS NULL
    LEFT JOIN page_versions v ON v.page_id = p.id AND v.number = p.version
    LEFT JOIN frames fr ON fr.id = m.place_id LEFT JOIN canvases cv ON cv.id = fr.canvas_id
    WHERE m.project_id = ?1 AND m.card_key = ?2 AND m.place_id < ?3
      AND (c.id IS NOT NULL OR p.id IS NOT NULL OR fr.id IS NOT NULL AND ",
    frame_archived_at!(),
    " IS NULL)
    GROUP BY m.place_id ORDER BY m.place_id DESC LIMIT ?4"
);

fn mention_from_row(row: &Row) -> rusqlite::Result<Mention> {
    let id = row.get(0)?;
    let texts: String = row.get(1)?;
    Ok(match row.get::<_, Option<String>>(2)? {
        Some(key) => {
            let mut texts: Vec<String> = serde_json::from_str(&texts).unwrap_or_default();
            texts.sort_unstable_by(|a, b| b.cmp(a));
            Mention::Card {
                card: Link {
                    id,
                    key,
                    title: row.get(3)?,
                    done: row.get(4)?,
                    archived: false,
                },
                texts,
            }
        }
        None => match row.get(5)? {
            Some(slug) => Mention::Page(PageRef {
                id,
                slug,
                title: row.get(6)?,
                archived: false,
            }),
            None => Mention::Frame {
                frame: FrameRef {
                    id,
                    title: row.get(7)?,
                    canvas: row.get(8)?,
                    archived: false,
                },
                comment_id: row.get(9)?,
            },
        },
    })
}

/// The cards, pages and frames with a text that cites this card: the latest made come first.
pub fn of_card(
    app: &App,
    actor: &Actor,
    slug: &str,
    card: &str,
    page: &PageRequest,
) -> Result<Page<Mention>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let card = cards::find(connection, access, card)?;
        let before = page.after::<String>()?.unwrap_or("~".into());
        let rows = query_all(
            connection,
            OF_CARD,
            (access.workspace_id(), &card.key, before, page.fetch()),
            mention_from_row,
        )?;
        Ok(Page::build(rows, page, |mention| mention.id().to_owned()))
    })
}

const OF_PAGE: &str = "
    SELECT c.id, c.key, c.title, col.kind = 'done', c.archived_at IS NOT NULL
    FROM card_mentions m
    JOIN cards c ON c.project_id = m.project_id AND c.key = m.card_key
    JOIN board_columns col ON col.id = c.column_id
    WHERE m.source_id = ?1 ORDER BY c.id";

/// The cards that the current text of a page cites, in the order they were created.
pub(in crate::service) fn by_page(connection: &Connection, page_id: &str) -> Result<Vec<Link>> {
    query_all(connection, OF_PAGE, [page_id], |row| {
        Ok(Link {
            id: row.get(0)?,
            key: row.get(1)?,
            title: row.get(2)?,
            done: row.get(3)?,
            archived: row.get(4)?,
        })
    })
}

// ---- The texts from before there was a table ----

/// How many texts are written down at a time, and how long others then have to write.
const BATCH: usize = 100;
const PAUSE: Duration = Duration::from_millis(10);

/// A text as it was read, with what it cites.
struct Old {
    kind: &'static str,
    id: String,
    place: String,
    /// Changes whenever the text does.
    stamp: Option<i64>,
    keys: Vec<String>,
}

/// Finds what the texts from before the table cite, without events. It reads them without keeping anyone from
/// writing, then writes little by little, and leaves a text that changed meanwhile to `write`. What a stopped
/// server left undone is done again. One workspace after the other, and one that does not open is left for next time.
pub fn catch_up(app: &App) -> Result<()> {
    for workspace in upkeep::round(app, upkeep::active(app)?) {
        if let Err(error) = catch_up_in(app, &workspace) {
            tracing::warn!("the mentions in workspace {workspace} are found later: {error}");
        }
    }
    Ok(())
}

fn catch_up_in(app: &App, workspace: &str) -> Result<()> {
    let pending = app.upkeep_read(workspace, |connection| {
        let sql = "SELECT EXISTS (SELECT 1 FROM card_mentions_pending)";
        Ok(connection.query_row(sql, [], |row| row.get::<_, bool>(0))?)
    })?;
    if !pending {
        return Ok(());
    }
    for batch in old_texts(app, workspace)?.chunks(BATCH) {
        app.upkeep_write(workspace, |tx| keep(tx, workspace, batch))?;
        std::thread::sleep(PAUSE);
    }
    app.upkeep_write(workspace, |tx| {
        tx.execute("DELETE FROM card_mentions_pending", [])?;
        Ok(())
    })
}

/// The texts of a workspace that cite something.
fn old_texts(app: &App, workspace: &str) -> Result<Vec<Old>> {
    // id, place, stamp, the card's own key, text
    const TEXTS: [(&str, &str); 3] = [
        (
            "description",
            "SELECT id, id, description_at, key, description FROM cards
             WHERE project_id = ?1 AND description GLOB '*[A-Z0-9]-[1-9]*'",
        ),
        (
            "comment",
            "SELECT cc.id, c.id, cc.edited_at, c.key, cc.body
             FROM cards c JOIN card_comments cc ON cc.card_id = c.id
             WHERE c.project_id = ?1 AND cc.body GLOB '*[A-Z0-9]-[1-9]*'",
        ),
        (
            "page",
            "SELECT p.id, p.id, p.version, NULL, v.body
             FROM pages p JOIN page_versions v ON v.page_id = p.id AND v.number = p.version
             WHERE p.project_id = ?1 AND v.body GLOB '*[A-Z0-9]-[1-9]*'",
        ),
    ];
    app.upkeep_read(workspace, |connection| {
        let mut all = Vec::new();
        for (kind, sql) in TEXTS {
            let texts = query_all(connection, sql, [workspace], |row| {
                let own: Option<String> = row.get(3)?;
                let mut keys = cited(row.get_ref(4)?.as_str()?);
                keys.retain(|key| Some(key) != own.as_ref());
                Ok(Old {
                    kind,
                    id: row.get(0)?,
                    place: row.get(1)?,
                    stamp: row.get(2)?,
                    keys,
                })
            })?;
            all.extend(texts.into_iter().filter(|text| !text.keys.is_empty()));
        }
        Ok(all)
    })
}

fn keep(tx: &WriteTx, workspace: &str, texts: &[Old]) -> Result<()> {
    for text in texts {
        let unchanged = match text.kind {
            "description" => "SELECT 1 FROM cards WHERE id = ?5 AND description_at IS ?6",
            "comment" => "SELECT 1 FROM card_comments WHERE id = ?5 AND edited_at IS ?6",
            _ => "SELECT 1 FROM pages WHERE id = ?5 AND version IS ?6",
        };
        tx.prepare_cached(&format!(
            "INSERT OR IGNORE INTO card_mentions
                 (project_id, card_key, place_id, source_kind, source_id)
             SELECT ?1, value, ?3, ?4, ?5 FROM json_each(?2) WHERE EXISTS ({unchanged})"
        ))?
        .execute((
            workspace,
            json!(text.keys).to_string(),
            &text.place,
            text.kind,
            &text.id,
            text.stamp,
        ))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::plan;

    #[test]
    fn a_key_is_a_word_of_its_own() {
        for (text, keys) in [
            ("CAS-4", "CAS-4"),
            ("See CAS-4, (CAS-5) and CAS-6.", "CAS-4 CAS-5 CAS-6"),
            (
                "CAS-4/CAS-5 CAS-4's #CAS-7: “CAS-8”",
                "CAS-4 CAS-5 CAS-7 CAS-8",
            ),
            ("CAS-4 CAS-4 X2-1 CAS-4… CAS-9-", "CAS-4 X2-1 CAS-9"),
            ("CAS-4の CAS-5를 看CAS-6吧", "CAS-4 CAS-5 CAS-6"),
            (
                "**CAS-4** _CAS-5_ ~~CAS-6~~ > CAS-7",
                "CAS-4 CAS-5 CAS-6 CAS-7",
            ),
            (
                "# CAS-1\n\n- CAS-2\n\n| a |\n|---|\n| CAS-3 |",
                "CAS-1 CAS-2 CAS-3",
            ),
            (
                "XCAS-4é éCAS-4 CAS-4b CAS_CAS-4 CAS-4_x A-CAS-4 CAS-4-b",
                "",
            ),
            ("cas-4 CAS-0 CAS-04 CAS- CAS-x -4 4-4 TOOLONG-4 CAS -4", ""),
            (
                "CAS-4.md v.CAS-4 CAS-4.5 CAS-4@x.y https://x.y/CAS-4 www.x.y/CAS-4",
                "",
            ),
            (
                "`CAS-4` [CAS-5](https://x.y) ![CAS-6](x) [[a|CAS-7]] [[CAS-8]]",
                "",
            ),
            (
                "```\nCAS-4\n```\n\n    CAS-5\n\n<i title=\"CAS-6\">\n\n<div>\nCAS-7\n</div>",
                "",
            ),
            ("CAS-99999999999999999999", ""),
        ] {
            assert_eq!(cited(text).join(" "), keys, "{text}");
        }
    }

    #[test]
    fn only_so_many_count_in_a_text() {
        let text: String = (1..=KEYS_MAX + 5).map(|n| format!("A-{n} ")).collect();
        let keys = cited(&text);
        assert_eq!((keys.len(), &*keys[KEYS_MAX - 1]), (KEYS_MAX, "A-1000"));
    }

    #[test]
    fn every_query_goes_through_an_index() {
        let cited = plan(CITED, ("w", "[]"));
        let news = plan(NEWS, ("w", "[]", "s"));
        let of_card = plan(OF_CARD, ("w", "A-1", "~", 21));
        let of_page = plan(OF_PAGE, ["p"]);
        for (plan, wanted) in [
            (&cited, "(project_id=? AND key=?)"),
            (&news, "(project_id=? AND key=?)"),
            (
                &news,
                "events_of_mentions (project_id=? AND subject_id=? AND <expr>=?)",
            ),
            (&of_card, "(project_id=? AND card_key=? AND place_id<?)"),
            (&of_page, "card_mentions_by_source (source_id=?)"),
            (&of_page, "(project_id=? AND key=?)"),
        ] {
            assert!(plan.contains(wanted), "{wanted} in\n{plan}");
        }
        for plan in [&cited, &news, &of_card, &of_page] {
            let scans = plan.lines().filter(|line| line.starts_with("SCAN"));
            assert!(
                scans.into_iter().all(|line| line.contains("wanted")),
                "{plan}"
            );
        }
        // The group's own order: a much cited card is not read whole for its first page.
        let sorted = of_card.lines().filter(|line| line.contains("ORDER BY"));
        assert_eq!(sorted.count(), 0, "{of_card}");
    }
}
