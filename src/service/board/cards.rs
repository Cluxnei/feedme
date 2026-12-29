//! Cards: finding, creating and changing them, and what blocks what.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Row, ToSql, named_params};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

use super::boards::{self, Board, Column};
use super::claims::{self, Claim};
use super::mentions::{self, Source, Where};
use super::{Kind, Person, Place, Priority, Siblings, change};
use crate::db::WriteTx;
use crate::page::{Page, PageRequest};
use crate::service::access::{Access, Actor, Role};
use crate::service::attachments::{self, FileRef};
use crate::service::canvas::frames::FrameRef;
use crate::service::events::{EventActor, NewEvent};
use crate::service::projects::{
    self, ProjectRef, Projects, board_archived_at, frame_archived_at, page_archived_at,
};
use crate::service::search::{Entry, MATCHING, Query};
use crate::service::wiki::PageRef;
use crate::service::{check_labels, check_text, clean_text, directory, new_id, query_all};
use crate::time::Timestamp;
use crate::{App, Error, Result};

const TITLE_MAX: usize = 200;
const DESCRIPTION_MAX: usize = 50_000;
/// How many cards one can wait for, and how many pages, and how many frames, it can have. Every change to a card reads them all
/// while nobody else can write.
pub(super) const LINKS_MAX: usize = 100;
/// How many cards one can hold up, and how many a page or a frame can be linked to.
pub(super) const LINKED_FROM_MAX: usize = 500;

#[derive(Debug, Clone, Serialize)]
pub struct Card {
    pub id: String,
    /// `FM-12`. Unique in the workspace, never reused, and stays when the prefix changes.
    pub key: String,
    pub title: String,
    /// Markdown.
    pub description: String,
    /// Who wrote the description last, and when.
    pub description_by: Option<EventActor>,
    pub description_at: Option<Timestamp>,
    pub labels: Vec<String>,
    pub priority: Priority,
    pub assignee: Option<Person>,
    /// Its board's.
    pub project: ProjectRef,
    pub board: Named,
    #[serde(skip)]
    pub board_archived: bool,
    pub column: CardColumn,
    pub position: i64,
    /// Not done, not archived nor on an archived board, and every blocker is done.
    pub ready: bool,
    pub blocked_by: Vec<Link>,
    pub blocks: Vec<Link>,
    /// The pages linked to it; see `pages`. Not those that its texts link to, nor those that mention it.
    pub pages: Vec<PageRef>,
    /// The frames of canvases linked to it; see `frames`.
    pub frames: Vec<FrameRef>,
    /// In the order they were attached.
    pub attachments: Vec<FileRef>,
    /// The active claim.
    pub claim: Option<Claim>,
    /// The last claim, if it ran out and nobody took the card since.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expired_claim: Option<Claim>,
    pub comments: i64,
    /// Grows whenever a field that `CardPatch` sets changes, except for the place in the column.
    pub version: i64,
    pub archived_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, Serialize)]
pub struct Named {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CardColumn {
    pub id: String,
    pub name: String,
    pub kind: Kind,
}

/// A card that another one, or a page, is linked to.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Link {
    pub id: String,
    pub key: String,
    pub title: String,
    pub done: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
}

/// A card in as few tokens as say what it is. What is empty is left out.
#[derive(Debug, Serialize)]
pub struct Summary<'a> {
    pub key: &'a str,
    pub title: &'a str,
    /// The slug of its project, if the workspace has several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<&'a str>,
    pub column: &'a str,
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub labels: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claimed_by: Option<&'a str>,
    /// The keys of the blockers that are not done.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<&'a str>,
    pub ready: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    pub version: i64,
}

impl Card {
    pub fn summary(&self) -> Summary<'_> {
        Summary {
            key: &self.key,
            title: &self.title,
            project: self.project.told(),
            column: &self.column.name,
            kind: self.column.kind,
            priority: Some(self.priority).filter(|priority| *priority != Priority::None),
            labels: &self.labels,
            assignee: self.assignee.as_ref().map(|person| person.name.as_str()),
            claimed_by: self.claim.as_ref().map(|claim| claim.agent.name.as_str()),
            blocked_by: self
                .pending_blockers()
                .map(|link| link.key.as_str())
                .collect(),
            ready: self.ready,
            archived: self.archived_at.is_some(),
            version: self.version,
        }
    }

    pub fn pending_blockers(&self) -> impl Iterator<Item = &Link> {
        self.blocked_by.iter().filter(|link| !link.done)
    }

    /// An event's payload: which card, and what else there is to say.
    pub(super) fn payload(&self, more: Value) -> Value {
        let mut payload = json!({ "key": self.key, "title": self.title });
        if let (Value::Object(payload), Value::Object(more)) = (&mut payload, more) {
            payload.extend(more);
        }
        payload
    }

    pub(in crate::service) fn record(
        &self,
        tx: &WriteTx,
        access: &Access,
        verb: &str,
        more: Value,
    ) -> Result<()> {
        let event = NewEvent {
            verb,
            subject_type: "card",
            subject_id: &self.id,
            payload: self.payload(more),
        };
        tx.record(access, event).map(drop)
    }
}

/// The one definition of ready, over the aliases of `FROM`.
const READY: &str = concat!(
    "(c.archived_at IS NULL AND ",
    board_archived_at!(),
    " IS NULL AND col.kind <> 'done' AND NOT EXISTS (
    SELECT 1 FROM card_dependencies d
    JOIN cards b ON b.id = d.blocker_id JOIN board_columns bc ON bc.id = b.column_id
    WHERE d.card_id = c.id AND bc.kind <> 'done'))"
);

const FROM: &str = "
    FROM cards c
    JOIN board_columns col ON col.id = c.column_id
    JOIN boards bo ON bo.id = col.board_id
    LEFT JOIN card_claims cl ON cl.card_id = c.id";

/// The same in this order, which SQLite then keeps to: the cards of `:in_column`, by its indexes.
const FROM_COLUMN: &str = "
    FROM board_columns col
    CROSS JOIN boards bo ON bo.id = col.board_id
    CROSS JOIN cards c ON c.column_id = col.id
    LEFT JOIN card_claims cl ON cl.card_id = c.id";

fn select() -> String {
    // The cards at the other end of the dependencies, as a JSON array.
    let links = |this: &str, other: &str| {
        format!(
            "(SELECT json_group_array(json_object('id', b.id, 'key', b.key, 'title', b.title,
                         'done', json(iif(bc.kind = 'done', 'true', 'false')),
                         'archived', json(iif(b.archived_at IS NULL, 'false', 'true')))
                     ORDER BY b.id)
              FROM card_dependencies d
              JOIN cards b ON b.id = d.{other} JOIN board_columns bc ON bc.id = b.column_id
              WHERE d.{this} = c.id)"
        )
    };
    format!(
        "SELECT c.id, c.key, c.title, c.description, c.labels, c.priority, c.position, c.version,
                c.archived_at, c.created_at, c.updated_at,
                c.assignee_kind, c.assignee_id, au.name AS assignee_name,
                c.description_by_kind, c.description_by_id, c.description_at,
                coalesce(du.name, 'system') AS description_by_name,
                bo.id AS board_id, bo.name AS board_name,
                bo.project_id AS in_project, {} IS NOT NULL AS board_archived,
                col.id AS column_id, col.name AS column_name, col.kind AS column_kind,
                {READY} AS ready, {} AS blocked_by, {} AS blocks,
                (SELECT json_group_array(json_object('id', p.id, 'slug', p.slug, 'title', v.title,
                            'archived', json(iif({} IS NULL, 'false', 'true')))
                        ORDER BY p.id)
                 FROM card_pages cp JOIN pages p ON p.id = cp.page_id
                 JOIN page_versions v ON v.page_id = p.id AND v.number = p.version
                 WHERE cp.card_id = c.id) AS pages,
                (SELECT json_group_array(json_object('id', fr.id, 'title', fr.title, 'canvas', cv.slug,
                            'archived', json(iif({} IS NULL, 'false', 'true')))
                        ORDER BY fr.id)
                 FROM card_frames cf JOIN frames fr ON fr.id = cf.frame_id JOIN canvases cv ON cv.id = fr.canvas_id
                 WHERE cf.card_id = c.id) AS frames,
                {} AS attachments,
                cl.agent_id, ca.name AS agent_name, cl.claimed_at, cl.expires_at, cl.lease_seconds,
                cl.expiry_logged,
                (SELECT count(*) FROM card_comments cc WHERE cc.card_id = c.id) AS comments
         {FROM}
         LEFT JOIN actors au ON au.id = c.assignee_id
         LEFT JOIN actors du ON du.id = c.description_by_id
         LEFT JOIN actors ca ON ca.id = cl.agent_id",
        board_archived_at!(),
        links("card_id", "blocker_id"),
        links("blocker_id", "card_id"),
        page_archived_at!(),
        frame_archived_at!(),
        attachments::refs("card_id", "c.id"),
    )
}

fn from_row(row: &Row, projects: &Projects, now: Timestamp) -> rusqlite::Result<Card> {
    let json = |name: &str| row.get::<_, String>(name);
    let claim = match row.get::<_, Option<String>>("agent_id")? {
        None => None,
        Some(id) => Some(Claim {
            agent: Named {
                id,
                name: row.get("agent_name")?,
            },
            claimed_at: row.get("claimed_at")?,
            expires_at: row.get("expires_at")?,
            lease_seconds: row.get("lease_seconds")?,
            expiry_logged: row.get("expiry_logged")?,
        }),
    };
    let (claim, expired_claim) = match claim {
        Some(claim) if claim.expires_at > now => (Some(claim), None),
        lapsed => (None, lapsed),
    };
    let assignee = match row.get::<_, Option<String>>("assignee_kind")? {
        None => None,
        Some(kind) => Some(Person {
            kind,
            id: row.get("assignee_id")?,
            name: row.get("assignee_name")?,
        }),
    };
    let description_by = match row.get::<_, Option<String>>("description_by_kind")? {
        None => None,
        Some(kind) => Some(EventActor {
            kind,
            id: row.get("description_by_id")?,
            name: row.get("description_by_name")?,
        }),
    };
    Ok(Card {
        id: row.get("id")?,
        key: row.get("key")?,
        title: row.get("title")?,
        description: row.get("description")?,
        description_by,
        description_at: row.get("description_at")?,
        labels: serde_json::from_str(&json("labels")?).unwrap_or_default(),
        priority: row.get("priority")?,
        assignee,
        project: projects.of_row(&row.get::<_, String>("in_project")?)?,
        board: Named {
            id: row.get("board_id")?,
            name: row.get("board_name")?,
        },
        board_archived: row.get("board_archived")?,
        column: CardColumn {
            id: row.get("column_id")?,
            name: row.get("column_name")?,
            kind: row.get("column_kind")?,
        },
        position: row.get("position")?,
        ready: row.get("ready")?,
        blocked_by: serde_json::from_str(&json("blocked_by")?).unwrap_or_default(),
        blocks: serde_json::from_str(&json("blocks")?).unwrap_or_default(),
        pages: serde_json::from_str(&json("pages")?).unwrap_or_default(),
        frames: serde_json::from_str(&json("frames")?).unwrap_or_default(),
        attachments: serde_json::from_str(&json("attachments")?).unwrap_or_default(),
        claim,
        expired_claim,
        comments: row.get("comments")?,
        version: row.get("version")?,
        archived_at: row.get("archived_at")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

/// Finds a card of the workspace by id or key, archived or not. Keys match in any case.
pub(in crate::service) fn find(
    connection: &Connection,
    access: &Access,
    reference: &str,
) -> Result<Card> {
    let (projects, now) = (Projects::of(connection, access)?, Timestamp::now());
    connection
        .prepare_cached(&format!(
            "{} WHERE c.project_id = ?1 AND (c.id = ?2 OR c.key = ?3)",
            select()
        ))?
        .query_row(
            (
                access.workspace_id(),
                reference,
                reference.to_ascii_uppercase(),
            ),
            |row| from_row(row, &projects, now),
        )
        .optional()?
        .ok_or(Error::NotFound("card"))
}

pub fn get(app: &App, actor: &Actor, slug: &str, card: &str) -> Result<Card> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        find(connection, access, card)
    })
}

/// Narrows a listing. Everything given must hold.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CardFilter {
    /// On the boards of this project, by id or slug.
    pub project: Option<String>,
    /// An id or a name.
    pub board: Option<String>,
    /// An id or a name. A name matches on every board, unless `board` is given.
    pub column: Option<String>,
    pub kind: Option<Kind>,
    pub label: Option<String>,
    /// A user or an agent, by id or name.
    pub assignee: Option<String>,
    pub ready: Option<bool>,
    /// Whether an agent holds it now.
    pub claimed: Option<bool>,
    /// The words of a search, in the title, key, labels, description and comments.
    pub q: Option<String>,
    /// Archived cards instead of the others.
    #[serde(default)]
    pub archived: bool,
}

/// By board, column and position.
pub fn list(
    app: &App,
    actor: &Actor,
    slug: &str,
    filter: &CardFilter,
    page: &PageRequest,
) -> Result<Page<Card>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let projects = Projects::of(connection, access)?;
        let project = filter.project.as_deref();
        let project = project.map(|project| projects.find(project)).transpose()?;
        let board = match &filter.board {
            None => None,
            Some(board) => {
                Some(boards::find(connection, &projects, project.as_ref(), board)?.id)
            }
        };
        let project = project.map(|project| project.id);
        let assignee = match &filter.assignee {
            None => None,
            Some(person) => directory::find(app, access, "assignee", person)?.id,
        };
        if let Some(column) = &filter.column {
            // A name with a typo should not look like an empty column.
            let exists: bool = connection.query_row(
                "SELECT EXISTS (SELECT 1 FROM board_columns col JOIN boards bo ON bo.id = col.board_id
                     WHERE (?1 IS NULL OR bo.project_id = ?1) AND (?2 IS NULL OR bo.id = ?2)
                       AND (col.id = ?3 OR col.name = ?3))",
                (&project, &board, column),
                |row| row.get(0),
            )?;
            if !exists {
                return Err(Error::NotFound("column"));
            }
        }
        let now = Timestamp::now();
        let after: Option<(i64, i64, i64)> = page.after()?;
        let (after_board, after_column, after_card) = after
            .map_or((None, None, None), |(board, column, card)| {
                (Some(board), Some(column), Some(card))
            });
        // An empty FTS query is an error to SQLite, and here it finds nothing.
        let words = match filter.q.as_deref().map(Query::new) {
            None => None,
            Some(None) => Some("\"\"".into()),
            Some(Some(query)) => Some(query.words),
        };
        let label = filter.label.as_deref().map(fold_label);
        let find = |from: From, in_column: Option<&str>, limit: i64| {
            query_all(
                connection,
                &finding(from, filter.archived),
                named_params! {
                    ":workspace": access.workspace_id(),
                    ":project": project,
                    ":board": board,
                    ":column": filter.column,
                    ":in_column": in_column,
                    ":kind": filter.kind,
                    ":assignee": assignee,
                    ":label": label,
                    ":ready": filter.ready,
                    ":claimed": filter.claimed,
                    ":words": words,
                    ":now": now,
                    ":after_board": after_board,
                    ":after_column": after_column,
                    ":after_card": after_card,
                    ":limit": limit,
                },
                |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?, row.get(3)?))),
            )
        };
        // First which cards, then all there is to say of those that are shown.
        let mut found: Vec<(String, (i64, i64, i64))> = Vec::new();
        if words.is_some() {
            found = find(From::Words, None, page.fetch())?;
        } else if filter.claimed == Some(true) {
            found = find(From::Claims, None, page.fetch())?;
        } else {
            // One column after the other, up to the last card of the page and no further.
            let columns: Vec<String> = query_all(
                connection,
                "SELECT col.id FROM boards bo JOIN board_columns col ON col.board_id = bo.id
                 WHERE (?1 IS NULL OR bo.project_id = ?1)
                   AND (?2 IS NULL OR (bo.position, col.position) >= (?2, ?3))
                 ORDER BY bo.position, col.position, col.id",
                (&project, after_board, after_column),
                |row| row.get(0),
            )?;
            for column in columns {
                let room = page.fetch() - found.len() as i64;
                if room == 0 {
                    break;
                }
                found.extend(find(From::Column, Some(&column), room)?);
            }
        }
        let found = Page::build(found, page, |(_, place)| *place);
        let ids = found.items.iter().map(|(id, _)| id.as_str());
        Ok(Page {
            items: load(connection, &projects, &ids.collect::<Vec<_>>())?,
            next_cursor: found.next_cursor,
        })
    })
}

/// The cards with these ids, in their order.
fn load(connection: &Connection, projects: &Projects, ids: &[&str]) -> Result<Vec<Card>> {
    let now = Timestamp::now();
    let sql = format!(
        "{} WHERE c.id IN (SELECT value FROM json_each(?1))",
        select()
    );
    let cards = query_all(connection, &sql, [json!(ids).to_string()], |row| {
        from_row(row, projects, now)
    })?;
    let cards = cards.into_iter().map(|card| (card.id.clone(), card));
    let mut cards: HashMap<String, Card> = cards.collect();
    Ok(ids.iter().filter_map(|id| cards.remove(*id)).collect())
}

const HELD: &str = "SELECT c.id FROM card_claims cl
     CROSS JOIN cards c ON c.id = cl.card_id
     JOIN board_columns col ON col.id = c.column_id JOIN boards bo ON bo.id = col.board_id
     WHERE cl.expiry_logged = 0 AND cl.expires_at > ?1 AND cl.agent_id = ?2 AND c.project_id = ?3
     ORDER BY bo.position, col.position, c.position";

/// The cards that the caller has claimed and still holds.
pub fn held(app: &App, actor: &Actor, slug: &str) -> Result<Vec<Card>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let of = (Timestamp::now(), actor.id(), access.workspace_id());
        let ids: Vec<String> = query_all(connection, HELD, of, |row| row.get(0))?;
        load(
            connection,
            &Projects::of(connection, access)?,
            &ids.iter().map(String::as_str).collect::<Vec<_>>(),
        )
    })
}

/// Where a listing starts from: what it reads the fewest cards by.
#[derive(Clone, Copy)]
enum From {
    /// The cards of `:in_column`, as they are ordered.
    Column,
    /// What matches `:words`.
    Words,
    /// What agents hold now.
    Claims,
}

/// Finds the cards of a listing: their ids, and their places for the cursor.
fn finding(from: From, archived: bool) -> String {
    let words = format!(
        "c.id IN (SELECT coalesce(cc.card_id, s.subject_id) FROM ({MATCHING}) m
              CROSS JOIN search_entries s ON s.id = m.id
              LEFT JOIN card_comments cc ON s.kind = 'comment' AND cc.id = s.subject_id
              WHERE s.project_id = :workspace
                AND s.kind IN ('card', 'comment'))"
    );
    let (tables, start) = match from {
        From::Column => (FROM_COLUMN, "col.id = :in_column"),
        From::Words => (FROM, words.as_str()),
        // An active claim has no expiry to be logged, which is what the index has.
        From::Claims => (
            FROM,
            "c.id IN (SELECT card_id FROM card_claims
                      WHERE expiry_logged = 0 AND expires_at > :now)",
        ),
    };
    // The unary + keeps SQLite from going through the workspace's cards instead. The last line is for all three
    // to take the same parameters.
    let archived = if archived { "IS NOT NULL" } else { "IS NULL" };
    format!(
        "SELECT c.id, bo.position, col.position, c.position {tables}
         WHERE {start} AND +c.project_id = :workspace AND +c.archived_at {archived}
           AND iif(:board IS NULL, {} IS NULL OR col.id = :column, bo.id = :board)
           AND (:project IS NULL OR bo.project_id = :project)
           AND (:column IS NULL OR col.id = :column OR col.name = :column)
           AND (:kind IS NULL OR col.kind = :kind)
           AND (:assignee IS NULL OR c.assignee_id = :assignee)
           AND (:label IS NULL OR EXISTS (SELECT 1 FROM json_each(c.labels) WHERE value = :label))
           AND (:ready IS NOT 1 OR col.kind <> 'done')
           AND (:ready IS NULL OR {READY} = :ready)
           AND (:claimed IS NULL
                OR (cl.expires_at IS NOT NULL AND cl.expires_at > :now) = :claimed)
           AND (:after_board IS NULL OR (bo.position, col.position, c.position)
                > (:after_board, :after_column, :after_card))
           AND :in_column IS :in_column AND :words IS :words
         ORDER BY bo.position, col.position, c.position LIMIT :limit",
        board_archived_at!()
    )
}

/// Which cards `:agent` can be handed: ready, not claimed, and not assigned to somebody else who is
/// still around, whose ids are the JSON array `:around` (`directory::around`).
fn available() -> String {
    format!(
        "c.archived_at IS NULL AND {READY}
           AND (cl.expires_at IS NULL OR cl.expires_at <= :now)
           AND (c.assignee_id IS NULL OR c.assignee_id = :agent
                OR c.assignee_id NOT IN (SELECT value FROM json_each(:around)))"
    )
}

/// How many cards the caller could claim, one after the other, without naming them.
pub fn count_available(app: &App, actor: &Actor, slug: &str) -> Result<i64> {
    let all = count_available_by_project(app, actor, slug)?;
    Ok(all.values().sum())
}

/// The same for each project, by its id. One with none is not there.
pub fn count_available_by_project(
    app: &App,
    actor: &Actor,
    slug: &str,
) -> Result<HashMap<String, i64>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let counts = query_all(
            connection,
            &count_of_available(),
            named_params! {
                ":now": Timestamp::now(),
                ":around": directory::around(app, access)?,
                ":agent": actor.id(),
            },
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(counts.into_iter().collect())
    })
}

/// Column by column, as SQLite does not by itself, to leave out all the cards that are done at once.
fn count_of_available() -> String {
    format!(
        "SELECT bo.project_id, count(*) FROM boards bo
         CROSS JOIN board_columns col ON col.board_id = bo.id
         CROSS JOIN cards c ON c.column_id = col.id
         LEFT JOIN card_claims cl ON cl.card_id = c.id
         WHERE {} GROUP BY bo.project_id",
        available()
    )
}

/// The id of the card that `claims::claim` hands out. By priority; then work that was started
/// before work that was not; then as they are on the board.
pub(super) fn next_ready(
    app: &App,
    connection: &Connection,
    access: &Access,
    agent_id: &str,
    (project, board): (Option<&str>, Option<&str>),
    label: Option<&str>,
) -> Result<Option<String>> {
    // The only writer waits for this, so each column is only asked for its best one.
    let columns: Vec<String> = query_all(
        connection,
        concat!(
            "SELECT col.id FROM boards bo JOIN board_columns col ON col.board_id = bo.id
             WHERE (?1 IS NULL OR bo.project_id = ?1) AND (?2 IS NULL OR bo.id = ?2)
               AND col.kind <> 'done' AND ",
            board_archived_at!(),
            " IS NULL ORDER BY col.kind = 'doing' DESC, bo.position, col.position"
        ),
        (project, board),
        |row| row.get(0),
    )?;
    let sql = best_of_column();
    let (now, label) = (Timestamp::now(), label.map(fold_label));
    let around = directory::around(app, access)?;
    let mut best: Option<(i64, String)> = None;
    for column in columns {
        let found = connection
            .prepare_cached(&sql)?
            .query_row(
                named_params! {
                    ":now": now,
                    ":around": around,
                    ":in_column": column,
                    ":label": label,
                    ":agent": agent_id,
                    ":above": best.as_ref().map_or(-1, |(priority, _)| *priority),
                },
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        // Only one of a higher priority goes before that of a column that comes first.
        best = found.or(best);
    }
    Ok(best.map(|(_, id)| id))
}

fn best_of_column() -> String {
    format!(
        "SELECT c.priority, c.id {FROM_COLUMN}
         WHERE col.id = :in_column AND c.priority > :above AND {}
           AND (:label IS NULL OR EXISTS (SELECT 1 FROM json_each(c.labels) WHERE value = :label))
         ORDER BY c.priority DESC, c.position LIMIT 1",
        available()
    )
}

/// Whom a card is given to, who may never have done anything here.
fn assign(app: &App, tx: &WriteTx, access: &Access, reference: &str) -> Result<Person> {
    let who = directory::find(app, access, "assignee", reference)?;
    tx.remember(&who)?;
    Ok(who.into())
}

fn fold_label(label: &str) -> String {
    label.trim().to_lowercase()
}

/// A markdown text as it is kept, of at most `max` characters.
pub(super) fn check_markdown(field: &'static str, value: String, max: usize) -> Result<String> {
    let value = clean_text(&value);
    if value.chars().count() > max {
        let message = format!("must be text of at most {max} characters");
        return Err(Error::invalid(field, message));
    }
    Ok(value)
}

/// Puts the card in the search index as it is now. Its comments are entries of their own.
pub(super) fn index(tx: &WriteTx, access: &Access, card: &Card) -> Result<()> {
    let labels = card.labels.join(" ");
    let mut body = vec![card.description.as_str(), &labels];
    body.retain(|text| !text.is_empty());
    tx.index(
        access,
        Entry {
            kind: "card",
            subject_id: &card.id,
            title: &format!("{} {}", card.key, card.title),
            body: &body.join("\n\n"),
        },
    )
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewCard {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub priority: Priority,
    pub assignee: Option<String>,
    /// Whose first board it goes to, by id or slug, or whose board `board` names. The only project if both are None: with
    /// several, one of them has to be said.
    pub project: Option<String>,
    /// The project's first board if None.
    pub board: Option<String>,
    /// The board's first `todo` column if None.
    pub column: Option<String>,
    /// `Bottom` if None.
    pub place: Option<Place>,
    #[serde(default)]
    pub blocked_by: Vec<String>,
}

pub fn create(app: &App, actor: &Actor, slug: &str, new: NewCard) -> Result<Card> {
    change(app, actor, slug, |tx, access| {
        let title = check_text("title", &new.title, TITLE_MAX)?;
        let description = check_markdown("description", new.description, DESCRIPTION_MAX)?;
        let labels = check_labels(&new.labels)?;
        let assignee = match &new.assignee {
            None => None,
            Some(person) => Some(assign(app, tx, access, person)?),
        };
        let projects = Projects::of(tx, access)?;
        let (board, column) = place_of_new(
            tx,
            &projects,
            new.project.as_deref(),
            (new.board.as_deref(), new.column.as_deref()),
        )?;
        if new.blocked_by.len() > LINKS_MAX {
            let message = format!("a card can wait for at most {LINKS_MAX} others");
            return Err(Error::invalid("blocked_by", message));
        }
        let mut blockers = Vec::new();
        for blocker in &new.blocked_by {
            let blocker = find(tx, access, blocker)?;
            check_blocks(&blocker)?;
            blockers.push(blocker);
        }

        let key: String = tx.query_row(
            "UPDATE board_settings SET last_card_number = last_card_number + 1
             WHERE project_id = ?1 RETURNING card_prefix || '-' || last_card_number",
            [&board.project.id],
            |row| row.get(0),
        )?;
        let place = new.place.unwrap_or(Place::Bottom);
        let position = room_in(tx, access, &column.id, &place, None)?.unwrap_or_default();
        let (id, now) = (new_id(), Timestamp::now());
        tx.execute(
            "INSERT INTO cards (id, project_id, key, column_id, position, title, description,
                 labels, priority, assignee_kind, assignee_id, created_at, updated_at,
                 description_by_kind, description_by_id, description_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12, ?13, ?14, ?12)",
            (
                &id,
                access.workspace_id(),
                key,
                &column.id,
                position,
                title,
                description,
                json!(labels).to_string(),
                new.priority,
                assignee.as_ref().map(|person| &person.kind),
                assignee.as_ref().map(|person| &person.id),
                now,
                actor.kind(),
                actor.id(),
            ),
        )?;
        // Nothing depends on a new card yet, so these cannot close a cycle.
        for blocker in &blockers {
            tx.execute(
                "INSERT OR IGNORE INTO card_dependencies (card_id, blocker_id) VALUES (?1, ?2)",
                (&id, &blocker.id),
            )?;
        }
        let card = find(tx, access, &id)?;
        index(tx, access, &card)?;
        let blocked_by: Vec<&str> = card
            .blocked_by
            .iter()
            .map(|link| link.key.as_str())
            .collect();
        let more = json!({
            "board": card.board.name, "column": card.column.name, "blocked_by": blocked_by,
        });
        card.record(tx, access, "created", more)?;
        mentions::write(tx, access, &source(&card), "", &card.description)?;
        Ok(card)
    })
}

/// The board and the column that a new card goes to.
fn place_of_new(
    tx: &WriteTx,
    projects: &Projects,
    project: Option<&str>,
    (board, column): (Option<&str>, Option<&str>),
) -> Result<(Board, Column)> {
    let board = match (board, column) {
        (Some(board), _) => {
            let project = project.map(|project| projects.find(project)).transpose()?;
            boards::find_open(tx, projects, project.as_ref(), board)?
        }
        // The id of a column says which board, and so which project.
        (None, Some(column)) if let Some(column) = boards::column_by_id(tx, column)? => {
            let project = project.map(|project| projects.find(project)).transpose()?;
            let board = boards::find_open(tx, projects, project.as_ref(), &column.board_id)?;
            return Ok((board, column));
        }
        (None, _) => {
            let project = projects.to_put_in(project, || boards::choices(tx, projects))?;
            boards::first(tx, projects, Some(&project.id))?
        }
    };
    let column = match column {
        None => boards::first_column(tx, &board.id, Kind::Todo)?,
        Some(column) => boards::find_column(tx, &board.id, column)?,
    };
    if column.board_id != board.id {
        return Err(Error::NotFound("column"));
    }
    Ok((board, column))
}

/// A card's description, as what may cite others.
fn source(card: &Card) -> Source<'_> {
    Source {
        kind: "description",
        id: &card.id,
        place: Where::Card(card),
    }
}

/// Whether one more card can wait for this one.
fn check_blocks(blocker: &Card) -> Result<()> {
    if blocker.blocks.len() < LINKED_FROM_MAX {
        return Ok(());
    }
    Err(Error::Conflict(format!(
        "{LINKED_FROM_MAX} cards wait for {} already, the most that can",
        blocker.key
    )))
}

/// Makes room for a card in a column; see `Siblings::make_room`.
fn room_in(
    tx: &WriteTx,
    access: &Access,
    column_id: &str,
    place: &Place,
    moving: Option<i64>,
) -> Result<Option<i64>> {
    let anchor = match place {
        Place::Top | Place::Bottom => None,
        Place::Before(other) | Place::After(other) => Some(find(tx, access, other)?.id),
    };
    Siblings::Cards(column_id).make_room(tx, place, anchor.as_deref(), moving)
}

/// What to change; None leaves a field as it is.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardPatch {
    /// The version that the change is based on. A card that has moved on refuses it.
    pub version: Option<i64>,
    pub title: Option<String>,
    pub description: Option<String>,
    /// All of them, replacing the ones it has.
    pub labels: Option<Vec<String>>,
    pub priority: Option<Priority>,
    /// `Some(None)`, `null` in JSON, assigns it to nobody.
    #[serde(default, deserialize_with = "present")]
    pub assignee: Option<Option<String>>,
    /// To the first board of this project, by id or slug, or the one that `board` names.
    pub project: Option<String>,
    /// To this board, by id or name: to its first column of the same kind, unless `column` says which.
    pub board: Option<String>,
    /// The name of a column of the same board, or of `board`, or the id of any in the workspace.
    pub column: Option<String>,
    /// In a new column, the bottom if None, or the top of a `done` one: the latest comes first.
    pub place: Option<Place>,
    pub archived: Option<bool>,
}

/// Tells `null` from a field that is not there.
fn present<'de, D: Deserializer<'de>>(source: D) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(source).map(Some)
}

/// Changes a card, recording one event for each kind of change.
///
/// While another agent's claim is active, its title, description, assignee, column and archiving
/// are refused, and so are its blockers. Labels, priority and place are not: they steer the work
/// without changing it under the one doing it.
///
/// A claim ends when its card leaves the `doing` columns: in a `done` one it was completed, in a
/// `todo` one or in the archive it was released.
pub fn update(app: &App, actor: &Actor, slug: &str, card: &str, patch: CardPatch) -> Result<Card> {
    change(app, actor, slug, |tx, access| {
        let card = find(tx, access, card)?;
        if let Some(version) = patch.version
            && version != card.version
        {
            return Err(Error::Stale {
                base: version,
                current: card.version,
            });
        }

        let mut next = card.clone();
        let mut changes = Map::new();
        let mut guarded = Vec::new();
        if let Some(title) = patch.title {
            next.title = check_text("title", &title, TITLE_MAX)?;
            if next.title != card.title {
                changes.insert(
                    "title".into(),
                    json!({ "from": card.title, "to": next.title }),
                );
                guarded.push("title");
            }
        }
        if let Some(description) = patch.description {
            next.description = check_markdown("description", description, DESCRIPTION_MAX)?;
            if next.description != card.description {
                // Without the texts, which would fill the log.
                changes.insert("description".into(), json!({}));
                guarded.push("description");
            }
        }
        if let Some(labels) = patch.labels {
            next.labels = check_labels(&labels)?;
            if next.labels != card.labels {
                changes.insert(
                    "labels".into(),
                    json!({ "from": card.labels, "to": next.labels }),
                );
            }
        }
        if let Some(priority) = patch.priority
            && priority != card.priority
        {
            next.priority = priority;
            changes.insert(
                "priority".into(),
                json!({ "from": card.priority, "to": priority }),
            );
        }
        if let Some(person) = patch.assignee {
            next.assignee = match person {
                None => None,
                Some(person) => match assign(app, tx, access, &person) {
                    // Who has it already may keep it, even if gone from the workspace since.
                    Err(Error::Invalid { .. }) if names_assignee(tx, &card, &person)? => {
                        card.assignee.clone()
                    }
                    found => Some(found?),
                },
            };
            if next.assignee != card.assignee {
                let name = |person: &Option<Person>| person.as_ref().map(|p| p.name.clone());
                let names = json!({ "from": name(&card.assignee), "to": name(&next.assignee) });
                changes.insert("assignee".into(), names);
                guarded.push("assignee");
            }
        }
        let to = destination(
            tx,
            access,
            &card,
            patch.project.as_deref(),
            (patch.board.as_deref(), patch.column.as_deref()),
        )?;
        let to = to.filter(|(column, _)| column.id != card.column.id);
        let column = to.as_ref().map(|(column, _)| column);
        if column.is_some() {
            guarded.push("column");
        }
        let archived = patch
            .archived
            .filter(|archived| *archived != card.archived_at.is_some());
        if archived.is_some() {
            guarded.push("archived");
        }
        if !guarded.is_empty() {
            claims::refuse_others(access, &card, &guarded.join(", "))?;
        }

        let now = Timestamp::now();
        if !changes.is_empty() {
            tx.execute(
                "UPDATE cards SET title = ?1, description = ?2, labels = ?3, priority = ?4,
                     assignee_kind = ?5, assignee_id = ?6 WHERE id = ?7",
                (
                    &next.title,
                    &next.description,
                    json!(next.labels).to_string(),
                    next.priority,
                    next.assignee.as_ref().map(|person| &person.kind),
                    next.assignee.as_ref().map(|person| &person.id),
                    &card.id,
                ),
            )?;
            if next.description != card.description {
                tx.execute(
                    "UPDATE cards SET description_by_kind = ?1, description_by_id = ?2,
                         description_at = ?3 WHERE id = ?4",
                    (actor.kind(), actor.id(), now, &card.id),
                )?;
            }
            next.record(tx, access, "updated", json!({ "changes": changes }))?;
            if next.description != card.description {
                let (before, after) = (&card.description, &next.description);
                mentions::write(tx, access, &source(&next), before, after)?;
            }
        }
        if let Some(archived) = archived {
            if archived {
                claims::end(tx, access, &next, true)?;
            }
            tx.execute(
                "UPDATE cards SET archived_at = ?1 WHERE id = ?2",
                (archived.then_some(now), &card.id),
            )?;
            let verb = if archived { "archived" } else { "restored" };
            next.record(tx, access, verb, json!({}))?;
        }
        let mut reordered = false;
        if let Some((column, project)) = &to {
            let completes =
                column.kind == Kind::Done && card.claim.is_some() && archived != Some(true);
            if column.kind != Kind::Doing {
                claims::end(tx, access, &next, !completes && archived != Some(true))?;
            }
            move_to(tx, access, &next, column, patch.place)?;
            let verb = if completes { "completed" } else { "moved" };
            let mut more = from_to(&card, column);
            if column.board_id != card.board.id {
                // A name says nothing of which board's column it was: `service::analytics` asks.
                more["from_board_id"] = card.board.id.clone().into();
                more["to_board_id"] = column.board_id.clone().into();
            }
            if *project != card.project {
                more["project"] = json!({ "from": card.project.name, "to": project.name });
            }
            next.record(tx, access, verb, more)?;
        } else if let Some(place) = &patch.place
            && let Some(position) =
                room_in(tx, access, &card.column.id, place, Some(card.position))?
        {
            tx.execute(
                "UPDATE cards SET position = ?1 WHERE id = ?2",
                (position, &card.id),
            )?;
            next.record(
                tx,
                access,
                "reordered",
                json!({ "column": card.column.name }),
            )?;
            reordered = true;
        }

        let changed = !changes.is_empty() || archived.is_some() || column.is_some();
        if !changed && !reordered {
            return Ok(card);
        }
        touch(tx, &card.id, changed)?;
        let card = find(tx, access, &card.id)?;
        if !changes.is_empty() {
            index(tx, access, &card)?;
        }
        Ok(card)
    })
}

/// The column that a patch moves a card to, and its project. None if it says nothing of that.
fn destination(
    tx: &WriteTx,
    access: &Access,
    card: &Card,
    project: Option<&str>,
    (board, column): (Option<&str>, Option<&str>),
) -> Result<Option<(Column, ProjectRef)>> {
    if project.is_none() && board.is_none() && column.is_none() {
        return Ok(None);
    }
    let projects = Projects::of(tx, access)?;
    let project = project.map(|project| projects.find(project)).transpose()?;
    let by_id = match column {
        Some(column) if board.is_none() => boards::column_by_id(tx, column)?,
        _ => None,
    };
    let board = match (board, &project) {
        (Some(board), _) => Some(boards::find(tx, &projects, project.as_ref(), board)?),
        // The id of a column says which board, in this project or not: `find_open` tells, below.
        (None, _) if by_id.is_some() => None,
        // It is there already.
        (None, Some(project)) if project.id == card.project.id => None,
        (None, Some(project)) if project.archived => {
            return Err(projects::Refusal::Archived(project.slug.clone()).into());
        }
        (None, Some(project)) => Some(boards::first(tx, &projects, Some(&project.id))?),
        (None, None) => None,
    };
    let column = match (column, &board) {
        (Some(column), _) => {
            let on = board.as_ref().map_or(&card.board.id, |board| &board.id);
            let column = boards::find_column(tx, on, column)?;
            if board.is_some() && column.board_id != *on {
                return Err(Error::NotFound("column"));
            }
            column
        }
        (None, Some(board)) if board.id != card.board.id => {
            boards::first_column(tx, &board.id, card.column.kind)?
        }
        (None, _) => return Ok(None),
    };
    if column.board_id == card.board.id {
        return Ok(Some((column, card.project.clone())));
    }
    // By its id, a column may be of any project.
    let board = boards::find_open(tx, &projects, project.as_ref(), &column.board_id)?;
    Ok(Some((column, board.project)))
}

/// Whether this is an id or a name of the card's assignee, whoever else has the same name.
fn names_assignee(connection: &Connection, card: &Card, reference: &str) -> Result<bool> {
    let Some(assignee) = &card.assignee else {
        return Ok(false);
    };
    if assignee.id == reference || assignee.name == reference {
        return Ok(true);
    }
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM actors WHERE id = ?1 AND username = ?2)",
        (&assignee.id, reference),
        |row| row.get(0),
    )?)
}

/// Notes that the card changed now, and gives it a new version if what changed is versioned.
pub(in crate::service) fn touch(tx: &WriteTx, card_id: &str, versioned: bool) -> Result<()> {
    tx.execute(
        "UPDATE cards SET updated_at = ?1, version = version + ?2 WHERE id = ?3",
        (Timestamp::now(), versioned, card_id),
    )?;
    Ok(())
}

/// Puts the card in another column, without recording it.
pub(super) fn move_to(
    tx: &WriteTx,
    access: &Access,
    card: &Card,
    column: &Column,
    place: Option<Place>,
) -> Result<()> {
    let place = place.unwrap_or(match column.kind {
        Kind::Done => Place::Top,
        _ => Place::Bottom,
    });
    let position = room_in(tx, access, &column.id, &place, None)?;
    tx.execute(
        "UPDATE cards SET column_id = ?1, position = ?2 WHERE id = ?3",
        (&column.id, position, &card.id),
    )?;
    Ok(())
}

/// Puts the card in a column where it was once, without recording it: before the one that is there now.
pub(super) fn put_at(tx: &WriteTx, card: &Card, column: &Column, position: i64) -> Result<()> {
    tx.execute(
        "UPDATE cards SET position = position + 1 WHERE column_id = ?1 AND position >= ?2
             AND EXISTS (SELECT 1 FROM cards WHERE column_id = ?1 AND position = ?2)",
        (&column.id, position),
    )?;
    tx.execute(
        "UPDATE cards SET column_id = ?1, position = ?2 WHERE id = ?3",
        (&column.id, position, &card.id),
    )?;
    Ok(())
}

pub(super) fn from_to(card: &Card, column: &Column) -> Value {
    json!({ "from": card.column.name, "to": column.name })
}

/// Makes `card` wait for `blocker` to be done. Refused if `blocker` already waits for `card`,
/// directly or through others.
pub fn add_blocker(
    app: &App,
    actor: &Actor,
    slug: &str,
    card: &str,
    blocker: &str,
) -> Result<Card> {
    change(app, actor, slug, |tx, access| {
        let card = find(tx, access, card)?;
        let blocker = find(tx, access, blocker)?;
        if card.blocked_by.iter().any(|link| link.id == blocker.id) {
            return Ok(card);
        }
        claims::refuse_others(access, &card, "blockers")?;
        if card.blocked_by.len() >= LINKS_MAX {
            return Err(Error::Conflict(format!(
                "{} waits for {LINKS_MAX} cards already, the most that it can",
                card.key
            )));
        }
        check_blocks(&blocker)?;
        let cycle: bool = tx.query_row(
            "WITH RECURSIVE waits_for (id) AS (
                 SELECT ?1
                 UNION
                 SELECT d.blocker_id FROM card_dependencies d JOIN waits_for w ON d.card_id = w.id
             )
             SELECT EXISTS (SELECT 1 FROM waits_for WHERE id = ?2)",
            [&blocker.id, &card.id],
            |row| row.get(0),
        )?;
        if cycle {
            return Err(Error::Conflict(format!(
                "a cycle: {} already waits for {}",
                blocker.key, card.key
            )));
        }
        tx.execute(
            "INSERT INTO card_dependencies (card_id, blocker_id) VALUES (?1, ?2)",
            (&card.id, &blocker.id),
        )?;
        dependency_changed(tx, access, &card, &blocker, "blocked")
    })
}

pub fn remove_blocker(
    app: &App,
    actor: &Actor,
    slug: &str,
    card: &str,
    blocker: &str,
) -> Result<Card> {
    change(app, actor, slug, |tx, access| {
        let card = find(tx, access, card)?;
        let blocker = find(tx, access, blocker)?;
        if !card.blocked_by.iter().any(|link| link.id == blocker.id) {
            return Err(Error::NotFound("blocker"));
        }
        claims::refuse_others(access, &card, "blockers")?;
        tx.execute(
            "DELETE FROM card_dependencies WHERE card_id = ?1 AND blocker_id = ?2",
            (&card.id, &blocker.id),
        )?;
        dependency_changed(tx, access, &card, &blocker, "unblocked")
    })
}

fn dependency_changed(
    tx: &WriteTx,
    access: &Access,
    card: &Card,
    blocker: &Card,
    verb: &str,
) -> Result<Card> {
    let blocker = json!({ "id": blocker.id, "key": blocker.key, "title": blocker.title });
    card.record(tx, access, verb, json!({ "blocker": blocker }))?;
    touch(tx, &card.id, false)?;
    find(tx, access, &card.id)
}

/// Whether the workspace has any card, or one of its projects, archived ones included.
pub fn exist(app: &App, actor: &Actor, slug: &str, project: Option<&str>) -> Result<bool> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let project = Projects::of(connection, access)?.filter(project)?;
        Ok(match project {
            None => connection.query_row(
                "SELECT EXISTS (SELECT 1 FROM cards WHERE project_id = ?1)",
                [access.workspace_id()],
                |row| row.get(0),
            )?,
            Some(project) => connection.query_row(
                "SELECT EXISTS (SELECT 1 FROM boards bo JOIN board_columns col ON col.board_id = bo.id
                                JOIN cards c ON c.column_id = col.id WHERE bo.project_id = ?1)",
                [project],
                |row| row.get(0),
            )?,
        })
    })
}

/// A board as the web shows it: each column with its first `limit` cards.
pub fn overview(
    app: &App,
    actor: &Actor,
    slug: &str,
    board: Option<&str>,
    limit: usize,
) -> Result<(Board, Vec<Vec<Card>>)> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let projects = Projects::of(connection, access)?;
        let board = match board {
            Some(board) => boards::find(connection, &projects, None, board)?,
            None => boards::first(connection, &projects, None)?,
        };
        let now = Timestamp::now();
        let sql = format!(
            "{} WHERE c.column_id = ?1 AND c.archived_at IS NULL ORDER BY c.position LIMIT ?2",
            select()
        );
        let cards = board.columns.iter().map(|column| {
            let params: [&dyn ToSql; 2] = [&column.id, &(limit as i64)];
            query_all(connection, &sql, params, |row| {
                from_row(row, &projects, now)
            })
        });
        let cards = cards.collect::<Result<_>>()?;
        Ok((board, cards))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::plan_of;

    #[test]
    fn a_listing_reads_a_column_in_its_order_and_stops() {
        for archived in [false, true] {
            let plan = plan_of(&finding(From::Column, archived));
            assert!(
                plan.contains("c USING INDEX cards_by_column (column_id=?)"),
                "{plan}"
            );
            assert!(!plan.contains("ORDER BY"), "{plan}");
        }
    }

    #[test]
    fn a_listing_of_words_or_claims_starts_from_them() {
        let words = plan_of(&finding(From::Words, false));
        let (index, entry) = (
            words.find("SCAN search_words"),
            words.find("SEARCH s USING INTEGER PRIMARY KEY"),
        );
        assert!(index.is_some() && index < entry, "{words}");
        let held = plan_of(HELD);
        let claims = plan_of(&finding(From::Claims, false));
        assert!(
            claims.contains("INDEX card_claims_to_expire (expires_at>?)"),
            "{claims}"
        );
        for plan in [words, claims, held] {
            assert!(
                plan.contains("SEARCH c USING INDEX sqlite_autoindex_cards_1 (id=?)"),
                "{plan}"
            );
        }
    }

    #[test]
    fn what_can_be_claimed_is_found_by_column() {
        let best = plan_of(&best_of_column());
        assert!(
            best.contains("cards_by_archiving (column_id=? AND archived_at=? AND priority>?)"),
            "{best}"
        );
        assert!(!best.contains("ORDER BY"), "{best}");
        let count = plan_of(&count_of_available());
        assert!(
            count.contains("cards_by_archiving (column_id=? AND archived_at=?)"),
            "{count}"
        );
    }
}
