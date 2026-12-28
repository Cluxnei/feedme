//! Who did what in a workspace: cards, pages and comments, counted out of the event log, so that it covers all that
//! was done before there was a page for it. What is counted is a day of UTC, like everything by day here.
//!
//! - A card is finished when it gets to a column of kind `done`, and only the first time: then, and by who moved it.
//! - A page's first version is its creation, and every later one an edit, an old one brought back included.
//! - What was archived since still counts, and so does what moved since to another board or project: nothing that moves is
//!   finished again, nor by somebody else. Events from before projects do not say between which boards a card went, and
//!   there the board that it is on has to do.

use std::collections::BTreeMap;

use rusqlite::Connection;
use serde::Deserialize;
use serde_json::json;

use super::board::{Kind, kind_of_default};
use super::events::EventActor;
use super::{Access, Actor, Role, query_all};
use crate::time::Timestamp;
use crate::{App, Result};

const DAY: i64 = 86_400_000;
/// At most this many authors are listed. All of them are in the totals.
const LISTED: usize = 100;
/// The most bars of a chart, by day and by week, that one still tells apart on a phone.
const BARS: i64 = 100;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub enum Period {
    #[serde(rename = "7")]
    Week,
    #[default]
    #[serde(rename = "30")]
    Month,
    #[serde(rename = "90")]
    Quarter,
    #[serde(rename = "all")]
    All,
}

impl Period {
    pub const EVERY: [Self; 4] = [Self::Week, Self::Month, Self::Quarter, Self::All];

    /// How many, today included. None for all of them.
    pub fn days(self) -> Option<i64> {
        match self {
            Self::Week => Some(7),
            Self::Month => Some(30),
            Self::Quarter => Some(90),
            Self::All => None,
        }
    }

    /// As an address has it.
    pub fn name(self) -> String {
        self.days().map_or("all".into(), |days| days.to_string())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    #[default]
    CardsCreated,
    CardsFinished,
    PagesCreated,
    PageEdits,
    Comments,
}

impl Measure {
    /// In the order they are shown, which is also that of `Counts`.
    pub const EVERY: [Self; 5] = [
        Self::CardsCreated,
        Self::CardsFinished,
        Self::PagesCreated,
        Self::PageEdits,
        Self::Comments,
    ];

    /// As an address has it.
    pub fn name(self) -> &'static str {
        match self {
            Self::CardsCreated => "cards_created",
            Self::CardsFinished => "cards_finished",
            Self::PagesCreated => "pages_created",
            Self::PageEdits => "page_edits",
            Self::Comments => "comments",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts([i64; 5]);

impl Counts {
    pub fn of(&self, measure: Measure) -> i64 {
        self.0[measure as usize]
    }

    fn all(&self) -> i64 {
        self.0.iter().sum()
    }
}

#[derive(Debug, Clone)]
pub struct Row {
    pub author: EventActor,
    pub counts: Counts,
}

/// How many days a bar of the charts is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grouping {
    Day,
    /// From Monday.
    Week,
    Month,
}

/// What was created from one day to another, both included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub first: Timestamp,
    pub last: Timestamp,
    pub cards: i64,
    pub pages: i64,
}

#[derive(Debug)]
pub struct Report {
    pub totals: Counts,
    /// The most first, and at most `LISTED` of them.
    pub authors: Vec<Row>,
    /// How many authors there are.
    pub all_authors: usize,
    pub grouping: Grouping,
    /// Oldest first, without a gap.
    pub spans: Vec<Span>,
}

pub fn report(
    app: &App,
    actor: &Actor,
    slug: &str,
    period: Period,
    sort: Measure,
) -> Result<Report> {
    report_at(app, actor, slug, period, sort, Timestamp::now())
}

/// `report` as it is at a time, for the tests.
pub fn report_at(
    app: &App,
    actor: &Actor,
    slug: &str,
    period: Period,
    sort: Measure,
    now: Timestamp,
) -> Result<Report> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let today = now.0.div_euclid(DAY);
        let from = period.days().map(|days| today - days + 1);
        let since = Timestamp(from.unwrap_or(0) * DAY);
        let mut authors = authors(connection, access, since)?;
        let mut totals = Counts::default();
        for row in &authors {
            for (total, count) in totals.0.iter_mut().zip(row.counts.0) {
                *total += count;
            }
        }
        authors.sort_by(|a, b| {
            let most = |row: &Row| (row.counts.of(sort), row.counts.all());
            most(b)
                .cmp(&most(a))
                .then_with(|| a.author.name.cmp(&b.author.name))
                .then_with(|| a.author.id.cmp(&b.author.id))
        });
        let all_authors = authors.len();
        authors.truncate(LISTED);
        let days = query_all(connection, DAYS, (access.workspace_id(), since), |row| {
            Ok((row.get(0)?, (row.get(1)?, row.get(2)?)))
        })?;
        let (grouping, spans) = spans(&days.into_iter().collect(), from, today);
        Ok(Report {
            totals,
            authors,
            all_authors,
            grouping,
            spans,
        })
    })
}

/// The condition of the index `events_counted`, word for word: SQLite only takes a partial index for a query that
/// has it.
macro_rules! counted {
    ($more:literal) => {
        concat!(
            "FROM events e WHERE e.project_id = ?1 AND e.verb IN ('created', 'commented', 'edited', 'restored', \
             'moved', 'completed', 'renamed', 'deleted') AND ",
            $more
        )
    };
}

/// By author and measure, since ?2. ?3 is what `done_names` found.
///
/// For the first time that a card was finished, all the times ever are looked at: whoever finished it again in the
/// period did not finish it then. `payload` is not in the index, so a card's moves are read in the log.
const AUTHORS: &str = concat!(
    "WITH names AS MATERIALIZED (
         SELECT value ->> 'name' AS name, value ->> 'since' AS since, value ->> 'until' AS until,
                value ->> 'board' AS board
         FROM json_each(?3)),
     finishes AS (
         SELECT e.subject_id AS card, e.id, e.actor_id, e.created_at ",
    counted!("e.subject_type = 'card' AND e.verb = 'completed'"),
    " UNION ALL
         SELECT e.subject_id, e.id, e.actor_id, e.created_at ",
    counted!("e.subject_type = 'card' AND e.verb = 'moved'"),
    "    AND EXISTS (
                SELECT 1 FROM names n
                WHERE n.name = e.payload ->> 'to' AND e.id > n.since AND e.id < n.until AND (n.board IS NULL
                    -- Where it was then: where it first left from since, or else where it is.
                    OR n.board = coalesce(
                        (SELECT m.payload ->> 'from_board_id' FROM events m
                         WHERE m.project_id = ?1 AND m.subject_id = e.subject_id AND m.id > e.id
                           AND m.verb IN ('moved', 'completed') AND m.payload ->> 'from_board_id' IS NOT NULL
                         ORDER BY m.id LIMIT 1),
                        (SELECT col.board_id FROM cards c JOIN board_columns col ON col.id = c.column_id
                         WHERE c.id = e.subject_id))))
            -- It was done already, on the board that it left.
            AND NOT (e.payload ->> 'from_board_id' IS NOT NULL AND EXISTS (
                SELECT 1 FROM names n
                WHERE n.name = e.payload ->> 'from' AND e.id > n.since AND e.id < n.until
                  AND (n.board IS NULL OR n.board = e.payload ->> 'from_board_id')))),
     counts AS (
         SELECT 0 AS measure, e.actor_id, count(*) AS many ",
    counted!("e.subject_type = 'card' AND e.verb = 'created' AND e.created_at >= ?2"),
    " GROUP BY e.actor_id
         UNION ALL
         SELECT 1, actor_id, count(*) FROM (
             SELECT actor_id, min(id), created_at FROM finishes GROUP BY card)
         WHERE created_at >= ?2 GROUP BY actor_id
         UNION ALL
         SELECT 2, e.actor_id, count(*) ",
    counted!("e.subject_type = 'page' AND e.verb = 'created' AND e.created_at >= ?2"),
    " GROUP BY e.actor_id
         UNION ALL
         SELECT 3, e.actor_id, count(*) ",
    counted!("e.subject_type = 'page' AND e.verb = 'edited' AND e.created_at >= ?2"),
    " GROUP BY e.actor_id
         UNION ALL
         SELECT 3, e.actor_id, count(*) ",
    counted!("e.subject_type = 'page' AND e.verb = 'restored' AND e.created_at >= ?2"),
    " GROUP BY e.actor_id
         UNION ALL
         SELECT 4, e.actor_id, count(*) ",
    counted!("e.subject_type = 'card' AND e.verb = 'commented' AND e.created_at >= ?2"),
    " GROUP BY e.actor_id)
     SELECT counts.measure, counts.many, counts.actor_id, coalesce(a.kind, 'system'), coalesce(a.name, 'system')
     FROM counts LEFT JOIN actors a ON a.id = counts.actor_id"
);

fn authors(connection: &Connection, access: &Access, since: Timestamp) -> Result<Vec<Row>> {
    let done = done_names(connection, access)?;
    let found = query_all(
        connection,
        AUTHORS,
        (access.workspace_id(), since, done),
        |row| {
            let author = EventActor {
                kind: row.get(3)?,
                id: row.get(2)?,
                name: row.get(4)?,
            };
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, author))
        },
    )?;
    let mut authors: BTreeMap<Option<String>, Row> = BTreeMap::new();
    for (measure, many, author) in found {
        let row = authors.entry(author.id.clone()).or_insert(Row {
            author,
            counts: Counts::default(),
        });
        row.counts.0[measure as usize] += many;
    }
    Ok(authors.into_values().collect())
}

/// Each day since ?2, as days since 1970, with the cards and the pages that were created on it.
const DAYS: &str = concat!(
    "SELECT e.created_at / 86400000 AS day, sum(e.subject_type = 'card'), sum(e.subject_type = 'page') ",
    counted!(
        "e.subject_type IN ('card', 'page') AND e.verb = 'created' AND e.created_at >= ?2 GROUP BY day"
    ),
);

/// A name that a column had, after one event and before another.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Named {
    name: String,
    since: i64,
    until: i64,
    /// None for a column that was deleted.
    board: Option<String>,
    done: bool,
}

const COLUMNS: &str = concat!(
    "SELECT e.subject_id, e.id, e.verb, e.payload ->> 'name', e.payload ->> 'from', e.payload ->> 'kind' ",
    counted!(
        "e.subject_type = 'column' AND e.verb IN ('created', 'renamed', 'deleted') ORDER BY +e.id"
    ),
);

/// What the columns of kind `done` were called and when, for the events of cards, which name a column by what it was
/// called at the time and nothing else. As JSON, for `AUTHORS`.
fn done_names(connection: &Connection, access: &Access) -> Result<String> {
    struct Column {
        /// None for a column that is not known to be of any: deleted, and called something else than a new board's.
        kind: Option<Kind>,
        board: Option<String>,
        name: String,
        since: i64,
    }
    let mut names: Vec<Named> = Vec::new();
    let mut end = |column: &Column, until: i64| {
        names.push(Named {
            name: column.name.clone(),
            since: column.since,
            until,
            board: column.board.clone(),
            done: column.kind == Some(Kind::Done),
        });
    };
    let mut columns: BTreeMap<String, Column> = query_all(
        connection,
        "SELECT col.id, col.kind, col.board_id, col.name
         FROM boards b JOIN board_columns col ON col.board_id = b.id",
        [],
        |row| {
            let column = Column {
                kind: row.get(1)?,
                board: row.get(2)?,
                name: row.get(3)?,
                since: 0,
            };
            Ok((row.get(0)?, column))
        },
    )?
    .into_iter()
    .collect();
    let events = query_all(connection, COLUMNS, [access.workspace_id()], |row| {
        let id: String = row.get(0)?;
        let (event, verb): (i64, String) = (row.get(1)?, row.get(2)?);
        let (name, from): (Option<String>, Option<String>) = (row.get(3)?, row.get(4)?);
        let kind: Option<Kind> = row.get(5)?;
        Ok((id, event, verb, name.unwrap_or_default(), from, kind))
    })?;
    for (id, event, verb, name, from, kind) in events {
        // The first that is heard of a column that is gone. If it was not created by itself, it came with its board.
        let before = from.unwrap_or_else(|| name.clone());
        let column = columns.entry(id.clone()).or_insert_with(|| Column {
            kind: kind.or_else(|| kind_of_default(&before)),
            board: None,
            name: before.clone(),
            since: 0,
        });
        match verb.as_str() {
            "created" => column.since = event,
            "renamed" => {
                column.name = before;
                end(column, event);
                (column.name, column.since) = (name, event);
            }
            _ => {
                column.name = name;
                end(column, event);
                columns.remove(&id);
            }
        }
    }
    for column in columns.values() {
        end(column, i64::MAX);
    }

    let done = names.iter().filter(|named| named.done).map(|named| {
        // Another board has a column of that name for something else: then it is for the card's board to say.
        let elsewhere = names.iter().any(|other| {
            !other.done
                && other.name == named.name
                && other.since < named.until
                && named.since < other.until
        });
        let board = elsewhere.then(|| named.board.clone().unwrap_or_default());
        json!({ "name": named.name, "since": named.since, "until": named.until, "board": board })
    });
    Ok(serde_json::Value::from_iter(done).to_string())
}

/// The days put together, so that a chart has no more bars than one can tell apart. Without a first day, from that of
/// the first thing created, and a week at the least.
fn spans(days: &BTreeMap<i64, (i64, i64)>, from: Option<i64>, today: i64) -> (Grouping, Vec<Span>) {
    let from = from.unwrap_or_else(|| {
        let first = days.keys().next().copied().unwrap_or(today);
        first.min(today - 6)
    });
    let grouping = match today - from + 1 {
        ..=BARS => Grouping::Day,
        many if many <= BARS * 7 => Grouping::Week,
        _ => Grouping::Month,
    };
    let mut spans = Vec::new();
    let mut first = start(grouping, from);
    while first <= today {
        // Some day of the next one, whichever: a month has 31 days at the most, and 28 at the least.
        let next = match grouping {
            Grouping::Day => first + 1,
            Grouping::Week => first + 7,
            Grouping::Month => start(grouping, first + 31),
        };
        let within = days.range(first..next).map(|(_, counts)| counts);
        let (cards, pages) = within.fold((0, 0), |sum, day| (sum.0 + day.0, sum.1 + day.1));
        spans.push(Span {
            first: Timestamp(first * DAY),
            last: Timestamp((next - 1).min(today) * DAY),
            cards,
            pages,
        });
        first = next;
    }
    (grouping, spans)
}

/// The first day of what a day is in.
fn start(grouping: Grouping, day: i64) -> i64 {
    match grouping {
        Grouping::Day => day,
        // 1 January 1970 was a Thursday.
        Grouping::Week => day - (day + 3).rem_euclid(7),
        Grouping::Month => day - (Timestamp(day * DAY).day_of_month() - 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::plan_of;

    /// Days since 1970.
    fn day(date: &str) -> i64 {
        let at: jiff::Timestamp = format!("{date}T00:00:00Z").parse().unwrap();
        at.as_millisecond() / DAY
    }

    #[test]
    fn the_counts_read_only_what_is_counted() {
        for (sql, whole) in [(AUTHORS, false), (DAYS, true), (COLUMNS, false)] {
            let plan = plan_of(sql);
            let events: Vec<&str> = plan.lines().filter(|step| step.contains(" e ")).collect();
            assert!(!events.is_empty(), "{plan}");
            for step in events {
                assert!(
                    step.contains(
                        "INDEX events_counted (project_id=? AND subject_type=? AND verb=?"
                    ),
                    "{plan}"
                );
                assert!(!whole || step.contains("COVERING"), "{plan}");
            }
        }
        // All but the moves of cards, for the name of the column, and nothing goes through all that there is.
        let plan = plan_of(AUTHORS);
        assert_eq!(plan.matches("e USING INDEX").count(), 1, "{plan}");
        let counted = "e USING COVERING INDEX events_counted \
                       (project_id=? AND subject_type=? AND verb=? AND created_at>?)";
        assert_eq!(plan.matches(counted).count(), 5, "{plan}");
        assert!(
            !plan.contains("SCAN e") && !plan.contains("SCAN c\n"),
            "{plan}"
        );
    }

    #[test]
    fn a_chart_has_as_many_bars_as_one_can_tell_apart() {
        let today = day("2026-12-24");
        let of = |first: &str| {
            let days = BTreeMap::from([(day(first), (2, 1)), (today, (1, 0))]);
            let (grouping, spans) = spans(&days, None, today);
            assert!(spans.len() <= 100, "{}", spans.len());
            assert!(
                spans
                    .windows(2)
                    .all(|two| two[0].last.0 + DAY == two[1].first.0)
            );
            assert_eq!(spans.last().unwrap().last.0, today * DAY);
            let sum = |of: fn(&Span) -> i64| spans.iter().map(of).sum::<i64>();
            let counted = days
                .values()
                .fold((0, 0), |sum, day| (sum.0 + day.0, sum.1 + day.1));
            assert_eq!((sum(|span| span.cards), sum(|span| span.pages)), counted);
            (grouping, spans.len(), spans[0].first.0 / DAY)
        };
        assert_eq!(of("2026-12-24"), (Grouping::Day, 7, day("2026-12-18")));
        assert_eq!(of("2026-10-01"), (Grouping::Day, 85, day("2026-10-01")));
        // A Wednesday, in a week that began on Monday.
        assert_eq!(of("2026-04-01"), (Grouping::Week, 39, day("2026-03-30")));
        assert_eq!(of("2024-02-29"), (Grouping::Month, 35, day("2024-02-01")));
        let (grouping, spans) = spans(&BTreeMap::new(), Some(today - 89), today);
        assert_eq!((grouping, spans.len()), (Grouping::Day, 90));
    }
}
