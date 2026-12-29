//! How much each workspace, person, agent and address uses the instance, and the brake on who uses far
//! too much of it. Counts only: never what was asked for or written.
//!
//! Both are kept in memory, for one process, as `throttle` is. `flush` adds the counts to the database
//! once a minute, in one write, so a crash loses a minute of them and a request never waits for the
//! writer. The brake is one token bucket for requests and one for writes, for each of them. It answers
//! 429 for as long as a bucket is empty and forgets by itself: suspending somebody is up to a person.
//!
//! Every request with a credential comes in through `auth::admit`, whichever the surface, and every
//! change is counted by `WriteTx::record`, once it is committed.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::access::{Actor, Role, require_instance_admin};
use super::attachments::{self, Room};
use super::{query_all, throttle, upkeep};
use crate::time::Timestamp;
use crate::{App, Error, Result};

/// Requests and changes a minute. Twice as many can come at once, after a quiet while. 0 is no limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Of one person or one agent.
    pub requests: u32,
    pub writes: u32,
    /// Of all the agents of a workspace. People are not held up by what its agents do.
    pub workspace_requests: u32,
    pub workspace_writes: u32,
    /// Requests of one address whose credential is not accepted. Those that are accepted do not count
    /// against the address, nor are held up by it: an office or a CI service shares one.
    pub refused: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            requests: 1200,
            writes: 300,
            workspace_requests: 6000,
            workspace_writes: 1500,
            refused: 60,
        }
    }
}

/// How long the counts are kept. Addresses are personal data, and are only of use while it goes on.
pub const DAYS_KEPT: i64 = 30;
pub const ADDRESS_DAYS_KEPT: i64 = 7;

/// Memory bound: what is new past it is let through uncounted until the next `flush`.
const MAX_KEYS: usize = 50_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Workspace,
    User,
    Agent,
    Address,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::User => "user",
            Self::Agent => "agent",
            Self::Address => "address",
        }
    }
}

type Key = (Kind, String);

fn key(actor: &Actor) -> Option<Key> {
    match actor {
        Actor::User { id } => Some((Kind::User, id.clone())),
        Actor::Agent { id } => Some((Kind::Agent, id.clone())),
        Actor::System => None,
    }
}

fn address_key(address: &str) -> Key {
    (Kind::Address, throttle::network(address))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Counts {
    requests: i64,
    writes: i64,
    refused: i64,
    limited: i64,
}

/// What is left to use now. Below zero after a change that was already on its way.
struct Bucket {
    left: f64,
    at: Instant,
}

impl Bucket {
    fn full(limit: u32, now: Instant) -> Self {
        Self {
            left: f64::from(limit) * 2.0,
            at: now,
        }
    }

    fn refill(&mut self, limit: u32, now: Instant) {
        let seconds = now.saturating_duration_since(self.at).as_secs_f64();
        let full = f64::from(limit) * 2.0;
        self.left = (self.left + seconds * f64::from(limit) / 60.0).min(full);
        self.at = now;
    }

    /// The seconds until there is one to take, None if there is.
    fn wait(&self, limit: u32) -> Option<u64> {
        if limit == 0 || self.left >= 1.0 {
            return None;
        }
        let seconds = (1.0 - self.left) * 60.0 / f64::from(limit);
        Some(seconds.ceil().max(1.0) as u64)
    }
}

struct Entry {
    /// Not in the database yet.
    counts: Counts,
    requests: Bucket,
    writes: Bucket,
}

pub struct Usage {
    limits: Limits,
    entries: Mutex<HashMap<Key, Entry>>,
}

impl Usage {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            entries: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<Key, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// (requests, writes) a minute. What is refused at an address is its requests.
    fn limits_of(&self, kind: Kind) -> (u32, u32) {
        let limits = &self.limits;
        match kind {
            Kind::User | Kind::Agent => (limits.requests, limits.writes),
            Kind::Workspace => (limits.workspace_requests, limits.workspace_writes),
            Kind::Address => (limits.refused, 0),
        }
    }

    /// The entry with its buckets as they are now. None past the memory bound.
    fn with<T>(&self, key: Key, now: Instant, f: impl FnOnce(&mut Entry) -> T) -> Option<T> {
        let (requests, writes) = self.limits_of(key.0);
        let mut entries = self.lock();
        if entries.len() >= MAX_KEYS && !entries.contains_key(&key) {
            return None;
        }
        let entry = entries.entry(key).or_insert_with(|| Entry {
            counts: Counts::default(),
            requests: Bucket::full(requests, now),
            writes: Bucket::full(writes, now),
        });
        entry.requests.refill(requests, now);
        entry.writes.refill(writes, now);
        Some(f(entry))
    }

    /// Counts a request of somebody known, or refuses it. `workspace_id` is an agent's.
    pub(super) fn request(&self, actor: &Actor, workspace_id: Option<&str>) -> Result<()> {
        self.request_at(actor, workspace_id, Instant::now())
    }

    fn request_at(&self, actor: &Actor, workspace_id: Option<&str>, now: Instant) -> Result<()> {
        let workspace = workspace_id.map(|id| (Kind::Workspace, id.to_owned()));
        for key in key(actor).into_iter().chain(workspace) {
            let (requests, writes) = self.limits_of(key.0);
            let wait = self.with(key, now, |entry| {
                entry.counts.requests += 1;
                let wait = entry.requests.wait(requests).max(entry.writes.wait(writes));
                match wait {
                    Some(_) => entry.counts.limited += 1,
                    None => entry.requests.left -= 1.0,
                }
                wait
            });
            if let Some(retry_after) = wait.flatten() {
                return Err(Error::RateLimited { retry_after });
            }
        }
        Ok(())
    }

    /// Counts a person's request in a workspace. It is their own limit that holds them up.
    pub fn visit(&self, workspace_id: &str) {
        let key = (Kind::Workspace, workspace_id.to_owned());
        self.with(key, Instant::now(), |entry| entry.counts.requests += 1);
    }

    /// Counts a committed change. It is the next request that finds out about the limit.
    pub(crate) fn wrote(&self, actor: &Actor, workspace_id: &str) {
        self.wrote_at(actor, workspace_id, Instant::now());
    }

    fn wrote_at(&self, actor: &Actor, workspace_id: &str, now: Instant) {
        let Some(actor) = key(actor) else { return };
        for key in [actor, (Kind::Workspace, workspace_id.to_owned())] {
            self.with(key, now, |entry| {
                entry.counts.writes += 1;
                entry.writes.left -= 1.0;
            });
        }
    }

    /// Counts a credential that was not accepted, and says to wait to who sends too many.
    pub(super) fn refused(&self, address: &str) -> Result<()> {
        self.refused_at(address, Instant::now())
    }

    fn refused_at(&self, address: &str, now: Instant) -> Result<()> {
        let limit = self.limits.refused;
        let wait = self.with(address_key(address), now, |entry| {
            entry.counts.requests += 1;
            entry.counts.refused += 1;
            let wait = entry.requests.wait(limit);
            match wait {
                Some(_) => entry.counts.limited += 1,
                None => entry.requests.left -= 1.0,
            }
            wait
        });
        match wait.flatten() {
            Some(retry_after) => Err(Error::RateLimited { retry_after }),
            None => Ok(()),
        }
    }

    /// A login that failed, or that `throttle` did not even try. It holds nothing up here.
    pub(super) fn failed_login(&self, user_id: Option<&str>, address: &str, throttled: bool) {
        let user = user_id.map(|id| (Kind::User, id.to_owned()));
        for key in user.into_iter().chain([address_key(address)]) {
            self.with(key, Instant::now(), |entry| {
                entry.counts.refused += 1;
                entry.counts.limited += i64::from(throttled);
            });
        }
    }

    /// Counts a limit that is kept elsewhere, as that on open event streams is.
    pub(crate) fn reached_a_limit(&self, actor: &Actor) {
        if let Some(key) = key(actor) {
            self.with(key, Instant::now(), |entry| entry.counts.limited += 1);
        }
    }

    /// Takes the counts out, and forgets who has none and is not being held back.
    fn drain(&self, now: Instant) -> Vec<(Key, Counts)> {
        let mut drained = Vec::new();
        self.lock().retain(|key, entry| {
            let (requests, writes) = self.limits_of(key.0);
            entry.requests.refill(requests, now);
            entry.writes.refill(writes, now);
            let counts = std::mem::take(&mut entry.counts);
            if counts != Counts::default() {
                drained.push((key.clone(), counts));
            }
            let full = |bucket: &Bucket, limit: u32| bucket.left >= f64::from(limit) * 2.0;
            !(full(&entry.requests, requests) && full(&entry.writes, writes))
        });
        drained
    }

    fn put_back(&self, drained: Vec<(Key, Counts)>) {
        for (key, counts) in drained {
            self.with(key, Instant::now(), |entry| {
                entry.counts.requests += counts.requests;
                entry.counts.writes += counts.writes;
                entry.counts.refused += counts.refused;
                entry.counts.limited += counts.limited;
            });
        }
    }
}

// ---- How far somebody is from a limit ----

/// Of requests or of changes. Null, both, where there is no limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Allowance {
    pub per_minute: Option<u32>,
    /// How many can be made at once, now.
    pub left: Option<u32>,
}

impl Allowance {
    fn of(limit: u32, left: f64) -> Self {
        let limited = limit > 0;
        Self {
            per_minute: limited.then_some(limit),
            // Below zero is as good as none.
            left: limited.then_some(left.max(0.0) as u32),
        }
    }

    /// The one that runs out first.
    pub fn tighter(self, other: Self) -> Self {
        match (self.left, other.left) {
            (Some(mine), Some(theirs)) if theirs < mine => other,
            (None, Some(_)) => other,
            _ => self,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Pace {
    pub requests: Allowance,
    pub writes: Allowance,
}

/// What somebody may still do before they are refused.
#[derive(Debug, Serialize)]
pub struct Standing {
    /// Of the caller alone.
    pub own: Pace,
    /// Of all the agents of the workspace together.
    pub workspace: Pace,
    pub files: Room,
}

impl Usage {
    fn pace(&self, key: Key) -> Pace {
        let (requests, writes) = self.limits_of(key.0);
        let left = self.with(key, Instant::now(), |entry| {
            (entry.requests.left, entry.writes.left)
        });
        // Past the memory bound nobody is held up.
        let full = |limit: u32| f64::from(limit) * 2.0;
        let left = left.unwrap_or((full(requests), full(writes)));
        Pace {
            requests: Allowance::of(requests, left.0),
            writes: Allowance::of(writes, left.1),
        }
    }
}

/// The caller's own, and their workspace's. It says nothing of who else uses how much.
pub fn standing(app: &App, actor: &Actor, slug: &str) -> Result<Standing> {
    let (workspace_id, files) = app.read(actor, slug, Role::Viewer, |connection, access| {
        let files = attachments::room(connection, app, access)?;
        Ok((access.workspace.id.clone(), files))
    })?;
    let own =
        key(actor).ok_or_else(|| Error::Forbidden("only who is counted has limits".into()))?;
    Ok(Standing {
        own: app.usage().pace(own),
        workspace: app.usage().pace((Kind::Workspace, workspace_id)),
        files,
    })
}

// ---- Keeping it ----

pub(super) fn hour_now() -> i64 {
    Timestamp::now().0 / 3_600_000
}

const FORGET_ADDRESSES: &str = "DELETE FROM usage WHERE hour < ?1 AND kind = 'address'";

/// Adds what was counted since the last time to the database, and drops what is too old. The server
/// calls it every minute and as it stops. It acts for nobody, which is why it takes no actor.
pub fn flush(app: &App) -> Result<()> {
    let drained = app.usage().drain(Instant::now());
    if drained.is_empty() {
        return Ok(());
    }
    let hour = hour_now();
    let written = app.platform_write(|tx| {
        let mut add = tx.prepare_cached(
            "INSERT INTO usage (hour, kind, id, requests, writes, refused, limited)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT DO UPDATE SET
                 requests = requests + excluded.requests, writes = writes + excluded.writes,
                 refused = refused + excluded.refused, limited = limited + excluded.limited",
        )?;
        for ((kind, id), counts) in &drained {
            add.execute((
                hour,
                kind.as_str(),
                id,
                counts.requests,
                counts.writes,
                counts.refused,
                counts.limited,
            ))?;
        }
        tx.execute("DELETE FROM usage WHERE hour < ?1", [hour - DAYS_KEPT * 24])?;
        tx.execute(FORGET_ADDRESSES, [hour - ADDRESS_DAYS_KEPT * 24])?;
        Ok(())
    });
    if written.is_err() {
        app.usage().put_back(drained);
    }
    written
}

/// The workspaces that were never measured, or changed since, or were measured before files were told apart from
/// texts. In the same hour counts too.
const CHANGED: &str = "SELECT w.id FROM (
         SELECT id, (SELECT max(hour) FROM usage_storage WHERE workspace_id = workspaces.id) AS measured
         FROM workspaces WHERE state = 'active') w
     WHERE w.measured IS NULL OR EXISTS (
         SELECT 1 FROM usage_storage WHERE workspace_id = w.id AND hour = w.measured AND files IS NULL)
     OR EXISTS (
         SELECT 1 FROM usage_days WHERE kind = 'workspace' AND id = w.id AND day >= w.measured / 24
             AND written >= w.measured)";

/// Measures the workspaces that changed since they last were. The server calls it every ten
/// minutes, and more often at first. The reading is done beside the writer; `octet_length` takes the size of a text without loading it.
pub fn measure(app: &App) -> Result<()> {
    let hour = hour_now();
    let changed: Vec<String> =
        app.platform_read(|connection| query_all(connection, CHANGED, [], |row| row.get(0)))?;
    let mut sizes = Vec::new();
    for id in upkeep::round(app, changed) {
        let measured = app.upkeep_read(&id, |connection| {
            Ok(connection.query_row(
                "SELECT
                   (SELECT coalesce(sum(octet_length(title) + octet_length(description)), 0)
                    FROM cards)
                 + (SELECT coalesce(sum(octet_length(body)), 0) FROM card_comments)
                 + (SELECT coalesce(sum(octet_length(title) + octet_length(body)), 0)
                    FROM page_versions)
                 + (SELECT coalesce(sum(size), 0) FROM frame_versions)
                 + (SELECT coalesce(sum(octet_length(body)), 0) FROM frame_comments),
                   (SELECT coalesce(sum(size), 0) FROM attachments)",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )?)
        });
        match measured {
            Ok((texts, files)) => sizes.push((id, texts + files, files)),
            // The others are measured all the same.
            Err(error) => tracing::warn!("cannot measure the workspace {id}: {error}"),
        }
    }
    if sizes.is_empty() {
        return Ok(());
    }
    app.platform_write(|tx| {
        for (id, bytes, files) in &sizes {
            tx.execute(
                "INSERT INTO usage_storage (workspace_id, hour, bytes, files) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT DO UPDATE SET bytes = excluded.bytes, files = excluded.files",
                (id, hour, bytes, files),
            )?;
        }
        // The newest one stays, however old: it is the size now.
        tx.execute(
            "DELETE FROM usage_storage AS old WHERE hour < ?1 AND EXISTS (
                 SELECT 1 FROM usage_storage newer
                 WHERE newer.workspace_id = old.workspace_id AND newer.hour > old.hour)",
            [hour - DAYS_KEPT * 24],
        )?;
        Ok(())
    })
}

// ---- Seeing it ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Window {
    /// This hour and the one before it: counts are kept by the hour.
    Hour,
    Day,
    Week,
}

impl Window {
    pub const ALL: [Self; 3] = [Self::Hour, Self::Day, Self::Week];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Week => "week",
        }
    }

    fn hours(self) -> i64 {
        match self {
            Self::Hour => 2,
            Self::Day => 24,
            Self::Week => 7 * 24,
        }
    }

    /// The requests and writes below which nothing is out of the ordinary.
    fn floors(self) -> (i64, i64) {
        match self {
            Self::Hour => (1_000, 200),
            Self::Day => (4_000, 800),
            Self::Week => (10_000, 2_000),
        }
    }
}

/// What is out of the ordinary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Flag {
    /// Was answered 429.
    Limited,
    /// Many logins or tokens that were not accepted.
    Refused,
    /// Many times what is usual for it; or a lot, for one with no past to compare with.
    Requests,
    Writes,
    Growth,
}

const TIMES_USUAL: i64 = 3;
/// For one that is new, times the floor.
const NEW_FACTOR: i64 = 5;
const MANY_REFUSED: i64 = 20;
const GROWTH_FLOOR: i64 = 20 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub kind: Kind,
    pub id: String,
    /// A slug, a username, `workspace/agent`, or an address. The id if it is gone.
    pub name: String,
    pub requests: i64,
    pub writes: i64,
    pub refused: i64,
    pub limited: i64,
    /// Bytes, of a workspace: now, and how many more than as the window began.
    pub storage: Option<i64>,
    pub growth: Option<i64>,
    pub flags: Vec<Flag>,
    pub suspended: bool,
}

/// At most this many are listed, the worst first.
pub const LISTED: usize = 100;

/// Who used the instance most in the window, the worst first: what is out of the ordinary, then who
/// reached a limit most, was refused most, wrote most and asked most.
pub fn report(app: &App, actor: &Actor, window: Window, kind: Option<Kind>) -> Result<Vec<Row>> {
    let mut rows = app.platform_read(|connection| {
        require_instance_admin(connection, actor)?;
        rows(connection, window, kind, hour_now())
    })?;
    rows.sort_by_key(|row| {
        std::cmp::Reverse((
            !row.flags.is_empty(),
            row.limited,
            row.refused,
            row.writes,
            row.requests,
        ))
    });
    rows.truncate(LISTED);
    Ok(rows)
}

/// What was used in the window, from its hour on (`?1`), beside what was before it.
const REPORT: &str = "WITH used AS (
         SELECT kind, id, sum(requests) AS requests, sum(writes) AS writes, sum(refused) AS refused,
                sum(limited) AS limited
         FROM usage WHERE hour >= ?1 AND (?2 IS NULL OR kind = ?2) GROUP BY kind, id
     ), compared AS (
         -- All there is, less what is in the window: what was before it.
         SELECT used.*, sum(d.requests) - used.requests AS requests_before,
                sum(d.writes) - used.writes AS writes_before, min(d.first) AS first
         FROM used CROSS JOIN usage_days d ON d.kind = used.kind AND d.id = used.id
         GROUP BY used.kind, used.id)
     SELECT used.*,
            coalesce(w.slug, u.username, aw.slug || '/' || a.name, used.id),
            (SELECT bytes FROM usage_storage s WHERE s.workspace_id = used.id
             ORDER BY hour DESC LIMIT 1),
            coalesce(
                (SELECT bytes FROM usage_storage s WHERE s.workspace_id = used.id AND s.hour < ?1
                 ORDER BY hour DESC LIMIT 1),
                (SELECT bytes FROM usage_storage s WHERE s.workspace_id = used.id
                 ORDER BY hour LIMIT 1)),
            EXISTS (SELECT 1 FROM suspensions x
                    WHERE x.subject_type = used.kind AND x.subject_id = used.id
                      AND x.lifted_at IS NULL AND (x.until IS NULL OR x.until > ?3))
     FROM compared used
     LEFT JOIN workspaces w ON used.kind = 'workspace' AND w.id = used.id
     LEFT JOIN users u ON used.kind = 'user' AND u.id = used.id
     LEFT JOIN agents a ON used.kind = 'agent' AND a.id = used.id
     LEFT JOIN workspaces aw ON aw.id = a.workspace_id";

fn rows(connection: &Connection, window: Window, kind: Option<Kind>, now: i64) -> Result<Vec<Row>> {
    let hours = window.hours();
    let start = now - hours + 1;
    query_all(
        connection,
        REPORT,
        (start, kind.map(Kind::as_str), Timestamp::now()),
        |row| {
            let (requests, writes): (i64, i64) = (row.get(2)?, row.get(3)?);
            let (refused, limited): (i64, i64) = (row.get(4)?, row.get(5)?);
            let first: i64 = row.get(8)?;
            // Of a window of this length, before this one.
            let usual = |before: i64| (first < start).then(|| before * hours / (start - first));
            let unusual = |value: i64, before: i64, floor: i64| match usual(before) {
                Some(usual) => value >= floor.max(usual * TIMES_USUAL),
                None => value >= floor * NEW_FACTOR,
            };
            let (many_requests, many_writes) = window.floors();
            let storage: Option<i64> = row.get(10)?;
            let growth = storage.zip(row.get::<_, Option<i64>>(11)?);
            let growth = growth.map(|(now, then)| now - then);
            let flags = [
                (Flag::Limited, limited > 0),
                (Flag::Refused, refused >= MANY_REFUSED),
                (
                    Flag::Requests,
                    unusual(requests, row.get(6)?, many_requests),
                ),
                (Flag::Writes, unusual(writes, row.get(7)?, many_writes)),
                (
                    Flag::Growth,
                    growth.is_some_and(|growth| growth >= GROWTH_FLOOR),
                ),
            ];
            Ok(Row {
                kind: match row.get::<_, String>(0)?.as_str() {
                    "workspace" => Kind::Workspace,
                    "user" => Kind::User,
                    "agent" => Kind::Agent,
                    _ => Kind::Address,
                },
                id: row.get(1)?,
                name: row.get(9)?,
                requests,
                writes,
                refused,
                limited,
                storage,
                growth,
                flags: flags
                    .into_iter()
                    .filter_map(|(flag, on)| on.then_some(flag))
                    .collect(),
                suspended: row.get(12)?,
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn small() -> Usage {
        Usage::new(Limits {
            requests: 60,
            writes: 6,
            workspace_requests: 90,
            workspace_writes: 9,
            refused: 6,
        })
    }

    fn wait(result: Result<()>) -> u64 {
        match result {
            Err(Error::RateLimited { retry_after }) => retry_after,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn holds_requests_up_and_lets_go_by_itself() {
        let (usage, now) = (small(), Instant::now());
        let (ana, rui) = (Actor::user("ana"), Actor::user("rui"));
        for _ in 0..120 {
            usage.request_at(&ana, None, now).unwrap();
        }
        assert_eq!(wait(usage.request_at(&ana, None, now)), 1);
        usage.request_at(&rui, None, now).unwrap();
        let later = now + Duration::from_secs(1);
        usage.request_at(&ana, None, later).unwrap();
        assert!(usage.request_at(&ana, None, later).is_err());
        // What was refused did not make the wait longer.
        let drained: HashMap<Key, Counts> = usage.drain(later).into_iter().collect();
        let counts = drained[&(Kind::User, "ana".into())];
        assert_eq!((counts.requests, counts.limited), (123, 2));
    }

    #[test]
    fn writes_beyond_the_limit_hold_the_next_requests_up() {
        let (usage, now) = (small(), Instant::now());
        let bot = Actor::agent("bot");
        for _ in 0..13 {
            usage.wrote_at(&bot, "casa", now);
        }
        // One over, and one more to have: 2 at 6 a minute.
        assert_eq!(wait(usage.request_at(&bot, Some("casa"), now)), 20);
        let later = now + Duration::from_secs(20);
        usage.request_at(&bot, Some("casa"), later).unwrap();
    }

    #[test]
    fn a_workspace_holds_up_its_agents_together_and_not_its_people() {
        let (usage, now) = (small(), Instant::now());
        for n in 0..19 {
            usage.wrote_at(&Actor::agent(format!("bot-{}", n % 4)), "casa", now);
        }
        let agent = Actor::agent("another");
        wait(usage.request_at(&agent, Some("casa"), now));
        usage.request_at(&agent, Some("loja"), now).unwrap();
        usage.request_at(&Actor::user("ana"), None, now).unwrap();
    }

    #[test]
    fn addresses_are_forgotten_without_reading_the_rest() {
        let plan = crate::service::plan_with(&crate::db::PLATFORM, FORGET_ADDRESSES, [1]);
        assert!(plan.contains("INDEX usage_addresses (hour<?)"), "{plan}");
    }

    #[test]
    fn what_changed_is_found_by_workspace() {
        let plan = crate::service::plan_with(&crate::db::PLATFORM, CHANGED, []);
        assert!(
            plan.contains("SEARCH usage_days USING PRIMARY KEY (kind=? AND id=? AND day>?)"),
            "{plan}"
        );
        assert!(
            plan.contains("SEARCH usage_storage USING PRIMARY KEY (workspace_id=?)"),
            "{plan}"
        );
    }

    #[test]
    fn a_report_reads_the_hours_of_its_window_and_days_before_it() {
        let params = (0, None::<&str>, 0);
        let plan = crate::service::plan_with(&crate::db::PLATFORM, REPORT, params);
        assert!(
            plan.contains("SEARCH usage USING PRIMARY KEY (hour>?)"),
            "{plan}"
        );
        assert!(
            plan.contains("SEARCH d USING PRIMARY KEY (kind=? AND id=?)"),
            "{plan}"
        );
    }

    #[test]
    fn zero_is_no_limit() {
        let usage = Usage::new(Limits {
            requests: 0,
            writes: 0,
            workspace_requests: 0,
            workspace_writes: 0,
            refused: 0,
        });
        let now = Instant::now();
        for _ in 0..10_000 {
            usage
                .request_at(&Actor::agent("bot"), Some("casa"), now)
                .unwrap();
            usage.wrote_at(&Actor::agent("bot"), "casa", now);
            usage.refused_at("1.1.1.1", now).unwrap();
        }
    }

    #[test]
    fn an_address_is_counted_as_its_network() {
        let (usage, now) = (small(), Instant::now());
        for n in 0..12 {
            usage
                .refused_at(&format!("2001:db8:1:2::{n:x}"), now)
                .unwrap();
        }
        wait(usage.refused_at("2001:db8:1:2:ffff::1", now));
        usage.refused_at("2001:db8:1:3::1", now).unwrap();
        assert_eq!(address_key("::ffff:10.0.0.1").1, "10.0.0.1");
        assert_eq!(address_key("2001:db8:1:2::9").1, "2001:db8:1:2::/64");
    }

    #[test]
    fn forgets_who_is_quiet_and_keeps_who_is_held_back() {
        let (usage, now) = (small(), Instant::now());
        let ana = Actor::user("ana");
        for _ in 0..121 {
            let _ = usage.request_at(&ana, None, now);
        }
        assert_eq!(usage.drain(now).len(), 1);
        assert!(usage.request_at(&ana, None, now).is_err());
        usage.drain(now + Duration::from_secs(600));
        assert!(usage.lock().is_empty());
    }
}
