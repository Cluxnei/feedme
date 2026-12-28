//! What a decision of the platform still has to do in a workspace's file: tell its log, let go of an agent's cards,
//! keep the search in step.
//!
//! The decision and its task are one transaction of the platform, and hold from there on. The task is done right after,
//! before whoever asked is answered, so that nobody notices that there are two files. If that is not possible, because
//! the server is killed or the file is busy or damaged, the answer does not wait: `run_due` does it later. A file keeps
//! the ids of the tasks that were done in it, in the transaction that does them, so none is done twice.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::access::{Access, Named};
use super::attachments::records;
use super::board::claims;
use super::events::{NewEvent, append};
use super::search::Entry;
use super::{new_id, query_all, upkeep, workspaces};
use crate::db::{PlatformTx, WriteTx};
use crate::time::Timestamp;
use crate::{App, Error, Result};

/// How long a file remembers the tasks that were done in it. A platform.db from a backup asks again for those of the
/// minutes between the copies.
const REMEMBERED: i64 = 30 * 24 * 60 * 60;
/// The longest that a task which fails waits to be tried again.
const LONGEST_WAIT: i64 = 60 * 60;

/// One after the other, in one transaction of the workspace.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Task {
    /// Who decided it.
    by: Named,
    steps: Vec<Step>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    Event {
        verb: String,
        subject_type: String,
        subject_id: String,
        payload: Value,
        /// When it was decided, in milliseconds.
        at: i64,
    },
    Index {
        kind: String,
        id: String,
        title: String,
    },
    Unindex {
        kind: String,
        id: String,
    },
    /// Of every card that this agent holds.
    Release {
        agent: String,
    },
    /// An attached file, that an instance's admin removes.
    RemoveFile {
        id: String,
        /// How long its bytes stay.
        keep_days: u32,
    },
}

/// The keys of the cards that were let go of, by the id of the agent that had them.
pub(crate) type Released = HashMap<String, Vec<String>>;

/// The tasks of a platform transaction, until it is committed.
#[derive(Default)]
pub(crate) struct Owed(Vec<(String, Task)>);

impl Owed {
    fn add(&mut self, access: &Access, step: Step) {
        let id = &access.workspace.id;
        // In the order in which they were decided.
        match self.0.last_mut() {
            Some((workspace, task)) if workspace == id && task.by == access.who => {
                task.steps.push(step);
            }
            _ => {
                let task = Task {
                    by: access.who.clone(),
                    steps: vec![step],
                };
                self.0.push((id.clone(), task));
            }
        }
    }

    /// Writes them down, and returns the workspace and the id of each.
    pub(crate) fn write(self, tx: &Connection) -> Result<Vec<(String, String)>> {
        let mut written = Vec::new();
        for (workspace, task) in self.0 {
            let id = new_id();
            let work = serde_json::to_string(&task).map_err(Error::internal)?;
            tx.execute(
                "INSERT INTO tasks (id, workspace_id, work, created_at) VALUES (?1, ?2, ?3, ?4)",
                (&id, &workspace, work, Timestamp::now()),
            )?;
            written.push((workspace, id));
        }
        Ok(written)
    }
}

impl PlatformTx<'_> {
    /// Tells the workspace's log of what this transaction does, once it is committed.
    pub fn record(&self, access: &Access, event: NewEvent) {
        let change = (access.actor.clone(), access.workspace.id.clone());
        self.changes.borrow_mut().push(change);
        self.tell(access, event);
    }

    /// `record` for a change that is nobody's to count.
    pub fn tell(&self, access: &Access, event: NewEvent) {
        self.owe(
            access,
            Step::Event {
                verb: event.verb.into(),
                subject_type: event.subject_type.into(),
                subject_id: event.subject_id.into(),
                payload: event.payload,
                at: Timestamp::now().0,
            },
        );
    }

    /// Has the workspace's search find something that only has a name.
    pub fn index(&self, access: &Access, kind: &str, id: &str, title: &str) {
        let (kind, id, title) = (kind.into(), id.into(), title.into());
        self.owe(access, Step::Index { kind, id, title });
    }

    pub fn unindex(&self, access: &Access, kind: &str, id: &str) {
        let (kind, id) = (kind.into(), id.into());
        self.owe(access, Step::Unindex { kind, id });
    }

    /// Has an agent let go of every card that it holds, as the actor of `access`.
    pub fn release_all(&self, access: &Access, agent: &str) {
        let agent = agent.into();
        self.owe(access, Step::Release { agent });
    }

    /// Has a file removed from its card or page, as the actor of `access`.
    pub fn remove_file(&self, access: &Access, id: &str, keep_days: u32) {
        let id = id.into();
        self.owe(access, Step::RemoveFile { id, keep_days });
    }

    fn owe(&self, access: &Access, step: Step) {
        self.owed.borrow_mut().add(access, step);
    }

    /// Says that somebody may do less in a workspace from now on: the answer waits for who is writing there, and the
    /// open pages and streams look again.
    pub fn touch(&self, workspace_id: &str) {
        self.touched.borrow_mut().push(workspace_id.to_owned());
    }
}

impl Task {
    fn apply(self, tx: &WriteTx, access: &Access) -> Result<Released> {
        let mut released = Released::new();
        tx.remember(&access.who)?;
        for step in self.steps {
            match step {
                Step::Event {
                    verb,
                    subject_type,
                    subject_id,
                    payload,
                    at,
                } => {
                    let event = NewEvent {
                        verb: &verb,
                        subject_type: &subject_type,
                        subject_id: &subject_id,
                        payload,
                    };
                    append(
                        tx,
                        access.workspace_id(),
                        &access.actor,
                        event,
                        Timestamp(at),
                    )?;
                }
                Step::Index { kind, id, title } => tx.index(
                    access,
                    Entry {
                        kind: &kind,
                        subject_id: &id,
                        title: &title,
                        body: "",
                    },
                )?,
                Step::Unindex { kind, id } => tx.unindex(access, &kind, &id)?,
                Step::Release { agent } => {
                    let keys = claims::release_all(tx, access, &agent)?;
                    released.insert(agent, keys);
                }
                Step::RemoveFile { id, keep_days } => {
                    records::remove_in(tx, access, &id, keep_days)?;
                }
            }
        }
        Ok(released)
    }
}

struct Waiting {
    id: String,
    work: String,
}

/// Does what waits for a workspace, in order, and returns what came of the task `wanted`: None if it still waits.
///
/// It waits for whoever is writing there, so that nothing which was allowed before the decision is saved after it.
pub(crate) fn settle(
    app: &App,
    workspace_id: &str,
    wanted: Option<&str>,
) -> Result<Option<Released>> {
    let workspace = app.platform_read(|db| workspaces::by_id(db, workspace_id))?;
    let Some(workspace) = workspace else {
        return Ok(None);
    };
    let (done, result) = app.settle_in(workspace_id, |tx| {
        // Read now that nobody else can do them.
        let waiting = app.platform_read(|db| {
            query_all(
                db,
                "SELECT id, work FROM tasks WHERE workspace_id = ?1 ORDER BY number LIMIT 500",
                [workspace_id],
                |row| {
                    Ok(Waiting {
                        id: row.get(0)?,
                        work: row.get(1)?,
                    })
                },
            )
        })?;
        for Waiting { id, work } in &waiting {
            if result_of(tx, id)?.is_some() {
                continue;
            }
            let task: Task = serde_json::from_str(work).map_err(Error::internal)?;
            let access = Access::of_task(workspace.clone(), task.by.clone());
            let released = task.apply(tx, &access)?;
            let now = Timestamp::now();
            tx.execute(
                "INSERT INTO applied_tasks (id, result, applied_at) VALUES (?1, ?2, ?3)",
                (
                    id,
                    serde_json::to_string(&released).unwrap_or_default(),
                    now,
                ),
            )?;
            let old = now.plus_seconds(-REMEMBERED);
            tx.execute("DELETE FROM applied_tasks WHERE applied_at < ?1", [old])?;
        }
        let result = match wanted {
            None => None,
            Some(wanted) => result_of(tx, wanted)?,
        };
        let done: Vec<String> = waiting.into_iter().map(|task| task.id).collect();
        Ok((done, result))
    })?;
    if !done.is_empty() {
        app.platform_write(|tx| {
            for id in &done {
                tx.execute("DELETE FROM tasks WHERE id = ?1", [id])?;
            }
            Ok(())
        })?;
    }
    Ok(result)
}

fn result_of(connection: &Connection, id: &str) -> Result<Option<Released>> {
    let found: Option<String> = connection
        .query_row(
            "SELECT result FROM applied_tasks WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.map(|result| serde_json::from_str(&result).unwrap_or_default()))
}

/// Does the tasks that could not be done when they were decided. The server calls it every few seconds. Returns how
/// many workspaces it settled.
pub fn run_due(app: &App) -> Result<usize> {
    let due: Vec<String> = app.platform_read(|db| {
        query_all(
            db,
            "SELECT DISTINCT workspace_id FROM tasks WHERE retry_at <= ?1",
            [Timestamp::now()],
            |row| row.get(0),
        )
    })?;
    let mut settled = 0;
    for workspace in upkeep::round(app, due) {
        match workspaces::finish(app, &workspace).and_then(|()| settle(app, &workspace, None)) {
            Ok(_) => settled += 1,
            Err(error) => postpone(app, &workspace, &error)?,
        }
    }
    Ok(settled)
}

/// The first one that waits keeps the others waiting, since they are done in order.
fn postpone(app: &App, workspace_id: &str, error: &Error) -> Result<()> {
    let why = match error {
        Error::Internal(cause) | Error::WorkspaceUnavailable(cause) => format!("{cause:#}"),
        other => other.to_string(),
    };
    tracing::warn!("a task of the workspace {workspace_id} waits: {why}");
    app.platform_write(|tx| {
        let attempts: i64 = tx.query_row(
            "SELECT coalesce(max(attempts), 0) FROM tasks WHERE workspace_id = ?1",
            [workspace_id],
            |row| row.get(0),
        )?;
        let wait = (5 << attempts.min(12)).min(LONGEST_WAIT);
        tx.execute(
            "UPDATE tasks SET attempts = attempts + 1, retry_at = ?2, last_error = ?3
             WHERE workspace_id = ?1",
            (workspace_id, Timestamp::now().plus_seconds(wait), why),
        )?;
        Ok(())
    })
}

/// A workspace whose file has tasks to come, for whoever runs the server.
#[derive(Debug, Serialize)]
pub struct Late {
    pub workspace: String,
    pub tasks: i64,
    pub attempts: i64,
    pub last_error: Option<String>,
}

pub fn late(app: &App) -> Result<Vec<Late>> {
    app.platform_read(|db| {
        query_all(
            db,
            "SELECT w.slug, count(*), max(t.attempts), max(t.last_error)
             FROM tasks t JOIN workspaces w ON w.id = t.workspace_id GROUP BY w.id ORDER BY w.slug",
            [],
            |row| {
                Ok(Late {
                    workspace: row.get(0)?,
                    tasks: row.get(1)?,
                    attempts: row.get(2)?,
                    last_error: row.get(3)?,
                })
            },
        )
    })
}
