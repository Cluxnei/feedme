//! The append-only event log: what the activity feed, live updates and history are made of.

use rusqlite::{Connection, OptionalExtension, Row, ToSql};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::access::{Access, Actor, Role};
use super::projects::{ProjectRef, Projects, project_of_card};
use super::{directory, query_all, workspaces};
use crate::db::workspaces::Stamp;
use crate::db::{PlatformTx, WriteTx};
use crate::page::{Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Error, Result};

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub id: i64,
    pub actor: EventActor,
    /// Past tense: `created`, `moved`.
    pub verb: String,
    pub subject: Subject,
    /// Where the subject is now. None of what is in no project, a member say, or of a column that is gone.
    pub project: Option<ProjectRef>,
    /// What a reader needs to understand the event without looking the subject up.
    pub payload: Value,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, Serialize)]
pub struct EventActor {
    pub kind: String,
    pub id: Option<String>,
    /// The current name: a user's display name, an agent's name, or `system`.
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Subject {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
}

pub struct NewEvent<'a> {
    pub verb: &'a str,
    pub subject_type: &'a str,
    pub subject_id: &'a str,
    pub payload: Value,
}

impl WriteTx<'_> {
    /// Records what this transaction does to the workspace. Call it in every service function that
    /// changes something: the event commits, or rolls back, with the change.
    pub fn record(&self, access: &Access, event: NewEvent) -> Result<i64> {
        let id = append(
            self,
            access.workspace_id(),
            &access.actor,
            event,
            Timestamp::now(),
        )?;
        self.changes.borrow_mut().push(access.actor.clone());
        Ok(id)
    }
}

/// `record` for what nobody asked for now: a claim that ran out, and what a task tells of, which happened `at` the time
/// of its decision and was counted then.
pub(super) fn append(
    tx: &WriteTx,
    project_id: &str,
    actor: &Actor,
    event: NewEvent,
    at: Timestamp,
) -> Result<i64> {
    tx.execute(
        "INSERT INTO events
             (project_id, actor_kind, actor_id, verb, subject_type, subject_id, payload, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        (
            project_id,
            actor.kind(),
            actor.id(),
            event.verb,
            event.subject_type,
            event.subject_id,
            event.payload.to_string(),
            at,
        ),
    )?;
    tx.recorded.set(true);
    Ok(tx.last_insert_rowid())
}

/// What happened to an account, which no workspace can read.
pub(super) fn append_of_account(tx: &PlatformTx, actor: &Actor, event: NewEvent) -> Result<()> {
    tx.execute(
        "INSERT INTO account_events
             (actor_kind, actor_id, verb, subject_type, subject_id, payload, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        (
            actor.kind(),
            actor.id(),
            event.verb,
            event.subject_type,
            event.subject_id,
            event.payload.to_string(),
            Timestamp::now(),
        ),
    )?;
    Ok(())
}

/// The id of the project that an event, `e`, is about.
const PROJECT: &str = concat!(
    "(CASE e.subject_type
          WHEN 'card' THEN ",
    project_of_card!("e.subject_id"),
    "     WHEN 'page' THEN (SELECT project_id FROM pages WHERE id = e.subject_id)
          WHEN 'board' THEN (SELECT project_id FROM boards WHERE id = e.subject_id)
          WHEN 'canvas' THEN (SELECT project_id FROM canvases WHERE id = e.subject_id)
          WHEN 'frame' THEN (SELECT pv.project_id FROM frames pf JOIN canvases pv ON pv.id = pf.canvas_id
                             WHERE pf.id = e.subject_id)
          WHEN 'column' THEN (SELECT pb.project_id FROM board_columns pl JOIN boards pb ON pb.id = pl.board_id
                              WHERE pl.id = e.subject_id)
          WHEN 'project' THEN e.subject_id END)"
);

/// Everything in a project that events are about, `?7` being its id. With `only`, that kind of event: the first project has
/// the workspace's id, and what is told of the workspace is of no project.
const SUBJECTS: &str = "
    SELECT c.id, NULL AS only FROM boards bo JOIN board_columns col ON col.board_id = bo.id
                JOIN cards c ON c.column_id = col.id WHERE bo.project_id = ?7
    UNION ALL SELECT col.id, NULL FROM boards bo JOIN board_columns col ON col.board_id = bo.id
              WHERE bo.project_id = ?7
    UNION ALL SELECT id, NULL FROM boards WHERE project_id = ?7
    UNION ALL SELECT id, NULL FROM pages WHERE project_id = ?7
    UNION ALL SELECT id, NULL FROM canvases WHERE project_id = ?7
    UNION ALL SELECT fr.id, NULL FROM canvases cv JOIN frames fr ON fr.canvas_id = cv.id WHERE cv.project_id = ?7
    UNION ALL SELECT ?7, 'project'";

const COLUMNS: &str = "
    SELECT e.id, e.actor_kind, e.actor_id,
           coalesce(a.name, 'system') AS actor_name,
           e.verb, e.subject_type, e.subject_id, e.payload, e.created_at";

/// All there is to say of the events, `e`, of a source.
fn select(source: &str) -> String {
    format!("{COLUMNS}, {PROJECT} FROM {source} e LEFT JOIN actors a ON a.id = e.actor_id")
}

fn from_row(row: &Row, projects: &Projects) -> rusqlite::Result<Event> {
    let payload: String = row.get(7)?;
    let project: Option<String> = row.get(9)?;
    Ok(Event {
        id: row.get(0)?,
        actor: EventActor {
            kind: row.get(1)?,
            id: row.get(2)?,
            name: row.get(3)?,
        },
        verb: row.get(4)?,
        subject: Subject {
            kind: row.get(5)?,
            id: row.get(6)?,
        },
        project: project.and_then(|id| projects.named(&id)),
        payload: serde_json::from_str(&payload).unwrap_or_default(),
        created_at: row.get(8)?,
    })
}

/// Narrows a listing. A subject id needs no type: ids are unique across types.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Filter {
    /// About what is in this project now, by id or slug.
    pub project: Option<String>,
    pub actor: Option<String>,
    pub subject_type: Option<String>,
    pub subject_id: Option<String>,
}

/// The query of `list`. Only with the conditions that are asked for: SQLite takes no index for one that
/// may turn out not to be, and would read the whole log.
fn narrowed(filter: &Filter, after: bool) -> String {
    let conditions = conditions(filter, after);
    format!(
        "{} WHERE e.project_id = ?1{conditions} ORDER BY e.id DESC LIMIT ?6",
        select("events")
    )
}

fn conditions(filter: &Filter, after: bool) -> String {
    let conditions = [
        (after, " AND e.id < ?2"),
        (filter.actor.is_some(), " AND e.actor_id = ?3"),
        (filter.subject_type.is_some(), " AND e.subject_type = ?4"),
        (filter.subject_id.is_some(), " AND e.subject_id = ?5"),
        // Told in the history of the card that is cited. Here, the text that cites it is told already.
        (filter.subject_id.is_none(), " AND e.verb <> 'mentioned'"),
        // Where a frame was put, for who watches its canvas: a stream (`since`) has it, and no list, however often
        // somebody moves things around.
        (true, " AND e.verb <> 'placed'"),
    ];
    conditions
        .into_iter()
        .filter_map(|(asked, condition)| asked.then_some(condition))
        .collect()
}

/// How many of the newest events are looked through for those of one project.
const NEWEST: i64 = 2000;

/// `narrowed`, of the project `?7` among the newest events that the filter lets through. The last column is how many
/// were looked at.
fn newest_of_project(filter: &Filter, after: bool) -> String {
    let conditions = conditions(filter, after);
    format!(
        "WITH newest AS MATERIALIZED (
             SELECT * FROM events e WHERE e.project_id = ?1{conditions} ORDER BY e.id DESC LIMIT {NEWEST}
         ) {} WHERE {PROJECT} = ?7 ORDER BY e.id DESC LIMIT ?6",
        select("newest")
    )
}

/// The same among all events, starting from what there is in the project: from each subject only as many as are asked
/// for, by its own index. What it takes depends on the project, however long the log of the others is.
fn all_of_project(filter: &Filter, after: bool) -> String {
    let conditions = conditions(filter, after);
    format!(
        "WITH found AS MATERIALIZED (
             SELECT n.id FROM ({SUBJECTS}) s CROSS JOIN events n ON n.id IN (
                 SELECT e.id FROM events e WHERE e.project_id = ?1 AND e.subject_id = s.id
                     AND (s.only IS NULL OR e.subject_type = s.only){conditions}
                 ORDER BY e.id DESC LIMIT ?6)
             ORDER BY n.id DESC LIMIT ?6 + 1
         ) {} WHERE e.id IN (SELECT id FROM found) AND {PROJECT} = ?7 ORDER BY e.id DESC LIMIT ?6",
        select("events")
    )
}

/// The newest events that a filter lets through, at most `limit`.
fn read(
    connection: &Connection,
    access: &Access,
    filter: &Filter,
    after: Option<i64>,
    limit: i64,
) -> Result<Vec<Event>> {
    let projects = Projects::of(connection, access)?;
    let project = projects.filter(filter.project.as_deref())?;
    let ask = |sql: &str| {
        let mut statement = connection.prepare_cached(sql)?;
        // Each query is given the parameters that it has.
        let given: [&dyn ToSql; 7] = [
            &access.workspace_id(),
            &after,
            &filter.actor,
            &filter.subject_type,
            &filter.subject_id,
            &limit,
            &project,
        ];
        let count = statement.parameter_count();
        let rows = statement.query_map(&given[..count], |row| from_row(row, &projects))?;
        Ok::<_, Error>(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    };
    if project.is_none() {
        return ask(&narrowed(filter, after.is_some()));
    }
    let newest = ask(&newest_of_project(filter, after.is_some()))?;
    if newest.len() as i64 >= limit {
        return Ok(newest);
    }
    ask(&all_of_project(filter, after.is_some()))
}

/// Newest first.
pub fn list(
    app: &App,
    actor: &Actor,
    slug: &str,
    filter: &Filter,
    page: &PageRequest,
) -> Result<Page<Event>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let after = page.after::<i64>()?;
        let rows = read(connection, access, filter, after, page.fetch())?;
        Ok(Page::build(rows, page, |event| event.id))
    })
}

/// How far apart files may be attached and still be one line.
const APART: i64 = 60 * 60 * 1000;
/// The most events that one page of `list_joined` goes through.
const JOINED_MOST: i64 = 2000;
/// How many names of files a line keeps.
const JOINED_NAMES: usize = 3;

/// `list` for who reads it as a feed: the files that someone attached one after the other to the same thing
/// are one event, however many. Its `payload` has `count` and the first `files` by name instead of `file`; its
/// time is the last one's, and its id the first one's, which stays the same while more arrive.
pub fn list_joined(
    app: &App,
    actor: &Actor,
    slug: &str,
    filter: &Filter,
    page: &PageRequest,
) -> Result<Page<Event>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let after = page.after::<i64>()?;
        let projects = Projects::of(connection, access)?;
        // Read as it is gone through, but for one project, where finding them is what takes long: fewer, then.
        let (most, mut found) = match filter.project {
            None => (JOINED_MOST, Vec::new()),
            Some(_) => {
                let most = 4 * page.fetch();
                (most, read(connection, access, filter, after, most + 1)?)
            }
        };
        found.reverse();
        let mut statement = connection.prepare_cached(&narrowed(filter, after.is_some()))?;
        let mut rows = match filter.project {
            Some(_) => None,
            None => Some(statement.query((
                access.workspace_id(),
                after,
                &filter.actor,
                &filter.subject_type,
                &filter.subject_id,
                JOINED_MOST + 1,
            ))?),
        };
        let mut next = || match &mut rows {
            None => Ok(found.pop()),
            Some(rows) => rows.next()?.map(|row| from_row(row, &projects)).transpose(),
        };
        let (mut items, mut read, mut more) = (Vec::<Event>::new(), 0, false);
        // When the oldest file of the last line was attached.
        let mut before = Timestamp(0);
        while let Some(event) = next()? {
            read += 1;
            let at = event.created_at;
            let joins = items
                .last()
                .is_some_and(|last| follows(last, &event) && before.0 - at.0 <= APART);
            if read > most || (!joins && items.len() == page.limit()) {
                more = true;
                break;
            }
            before = at;
            match items.last_mut().filter(|_| joins) {
                Some(last) => join(last, event),
                None => items.push(event),
            }
        }
        let next_cursor = items
            .last()
            .filter(|_| more)
            .map(|last| crate::page::cursor(&last.id));
        Ok(Page { items, next_cursor })
    })
}

/// Whether both tell of a file attached by the same one to the same thing.
fn follows(last: &Event, event: &Event) -> bool {
    last.verb == "file_attached"
        && event.verb == last.verb
        && event.subject.id == last.subject.id
        && event.subject.kind == last.subject.kind
        && event.actor.id == last.actor.id
        && event.actor.kind == last.actor.kind
}

fn join(last: &mut Event, event: Event) {
    last.id = event.id;
    let Value::Object(payload) = &mut last.payload else {
        return;
    };
    let file = &event.payload["file"];
    if let Some(first) = payload.remove("file") {
        payload.remove("attachment_id");
        payload.insert("files".into(), Value::Array(vec![first]));
        payload.insert("count".into(), 1.into());
    }
    let count = payload["count"].as_u64().unwrap_or(1) + 1;
    payload.insert("count".into(), count.into());
    if let Some(Value::Array(files)) = payload.get_mut("files")
        && files.len() < JOINED_NAMES
    {
        files.push(file.clone());
    }
}

/// Who a listing by `actor` is about. None for an id that says nothing in this workspace: neither its
/// agent, nor one of its people, nor someone who did something in it.
pub fn find_actor(app: &App, actor: &Actor, slug: &str, id: &str) -> Result<Option<EventActor>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let found = match directory::name_of(app, access, id)? {
            Some(found) => Some(found),
            None => connection
                .query_row(
                    "SELECT kind, name FROM actors WHERE id = ?2
                         AND EXISTS (SELECT 1 FROM events WHERE project_id = ?1 AND actor_id = ?2)",
                    (access.workspace_id(), id),
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?,
        };
        Ok(found.map(|(kind, name)| EventActor {
            kind,
            id: Some(id.to_owned()),
            name,
        }))
    })
}

/// Oldest first, from just after `after`: how a stream catches up.
pub fn since(app: &App, actor: &Actor, slug: &str, after: i64, limit: usize) -> Result<Vec<Event>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        since_in(connection, access, after, limit)
    })
}

fn since_in(
    connection: &Connection,
    access: &Access,
    after: i64,
    limit: usize,
) -> Result<Vec<Event>> {
    let projects = Projects::of(connection, access)?;
    query_all(
        connection,
        &format!(
            "{} WHERE e.project_id = ?1 AND e.id > ?2 ORDER BY e.id LIMIT ?3",
            select("events")
        ),
        (access.workspace_id(), after, limit as i64),
        |row| from_row(row, &projects),
    )
}

/// `since`, for a stream that only looks whether there is something: the file is not opened if nobody, in this
/// process or in another, wrote to it since `seen`. The access is asked for all the same.
pub(crate) fn news(
    app: &App,
    actor: &Actor,
    slug: &str,
    after: i64,
    limit: usize,
    seen: &mut Option<Stamp>,
) -> Result<Vec<Event>> {
    let id = workspaces::get(app, actor, slug)?.workspace.id;
    let stamp = app.stamp(&id);
    if seen.as_ref() == Some(&stamp) {
        return Ok(Vec::new());
    }
    let events = since(app, actor, slug, after, limit)?;
    // A full batch has more behind it, and what is written right now may not show.
    *seen = (events.len() < limit && stamp.is_settled()).then_some(stamp);
    Ok(events)
}

/// The id of the workspace's newest event, 0 if none. A page rendered after reading it can open
/// its stream from there without a gap.
pub fn latest_id(app: &App, actor: &Actor, slug: &str) -> Result<i64> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        connection
            .query_row(
                "SELECT coalesce(max(id), 0) FROM events WHERE project_id = ?1",
                [access.workspace_id()],
                |row| row.get(0),
            )
            .map_err(Error::from)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{plan, plan_of};

    #[test]
    fn a_narrowed_list_reads_only_what_it_is_about() {
        let some = || Some("x".to_owned());
        let plan =
            |filter: &Filter, after| plan(&narrowed(filter, after), ("w", 9, "x", "x", "x", 51));
        let everything = plan(&Filter::default(), true);
        assert!(
            everything.contains("(project_id=? AND id<?)"),
            "{everything}"
        );
        let actor = Filter {
            actor: some(),
            ..Filter::default()
        };
        let actor = plan(&actor, false);
        assert!(actor.contains("(project_id=? AND actor_id=?)"), "{actor}");
        for subject_type in [None, some()] {
            let subject = Filter {
                subject_id: some(),
                subject_type,
                ..Filter::default()
            };
            let subject = plan(&subject, false);
            assert!(
                subject.contains("(project_id=? AND subject_id=?)"),
                "{subject}"
            );
            assert!(!subject.contains("TEMP B-TREE"), "{subject}");
        }
    }

    #[test]
    fn a_project_s_events_are_found_among_the_newest_or_by_its_own_subjects() {
        let filter = Filter::default();
        let newest = plan_of(&newest_of_project(&filter, true));
        assert!(
            newest.contains("SEARCH e USING INDEX events_by_project (project_id=? AND id<?)"),
            "{newest}"
        );
        let all = plan_of(&all_of_project(&filter, true));
        assert!(
            all.contains("events_by_subject (project_id=? AND subject_id=? AND id<?)"),
            "{all}"
        );
        for step in ["SCAN e", "SCAN n", "SCAN c", "SCAN events", "SCAN fr"] {
            assert!(
                !all.lines().any(|line| line.trim() == step),
                "{step}: {all}"
            );
        }
    }
}
