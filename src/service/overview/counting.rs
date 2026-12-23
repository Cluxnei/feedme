//! The calls of the last minute, in memory, and how they get to the database.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension};

use super::super::usage::hour_now;
use crate::db::PlatformTx;
use crate::operation::{Operation, Surface};
use crate::{App, Error, Reason, Result};

/// Memory bounds, for each kind of count. What is new past them is let through uncounted until the next `flush`.
const MAX_KEYS: usize = 20_000;

// What an hour or a day can add to the database, however many clients and agents make themselves up.

/// Clients in a day. The rest are 'other'.
pub(super) const CLIENTS_A_DAY: usize = 100;
/// Clients that one agent can bring in a day, so that it cannot use them all up.
pub(super) const CLIENTS_OF_AN_AGENT: i64 = 5;
/// Rows of `overview_calls` in an hour that name a client. Past it, new ones are of 'other'.
pub(super) const ROWS_WITH_CLIENT: i64 = 500;
/// And in all. Past it, what is new is not counted.
pub(super) const ROWS_AN_HOUR: i64 = 1000;
/// Rows of `overview_agent_refusals` in an hour: of one agent, and in all.
pub(super) const REFUSALS_OF_AN_AGENT: i64 = 20;
pub(super) const REFUSALS_AN_HOUR: i64 = 1000;

pub(super) const OTHER: &str = "other";

/// A client by the name and version that it gave itself. Anybody can send anything there.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Client {
    name: Arc<str>,
    version: Arc<str>,
}

impl Client {
    pub const NAME_MAX: usize = 40;
    pub const VERSION_MAX: usize = 20;

    /// None if nothing is left of the name.
    pub fn new(name: &str, version: &str) -> Option<Self> {
        let clean = |text: &str, max: usize| -> Arc<str> {
            let fine = |c: &char| c.is_ascii_alphanumeric() || " ._+/-".contains(*c);
            let text: String = text.chars().take(max * 4).filter(fine).take(max).collect();
            text.trim().into()
        };
        let name = clean(name, Self::NAME_MAX);
        // Those two are ours.
        let taken = name.is_empty() || &*name == OTHER;
        (!taken).then(|| Self {
            version: clean(version, Self::VERSION_MAX),
            name,
        })
    }

    /// The command line, by its `User-Agent`. Of other programs that call the API nothing is kept.
    pub fn command_line(user_agent: &str) -> Option<Self> {
        let version = user_agent.strip_prefix("feedme-cli/")?;
        Self::new("feedme-cli", version)
    }

    fn other() -> Self {
        Self {
            name: OTHER.into(),
            version: "".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    Done,
    /// It was right not to do it, or who asked cannot tell why not.
    Refused(Reason),
    /// It is our fault.
    Failed(Reason),
}

impl Outcome {
    pub fn of(error: &Error) -> Self {
        Self::by_status(error.status(), error.reason())
    }

    pub fn by_status(status: u16, reason: Reason) -> Self {
        match status {
            ..400 => Self::Done,
            400..500 => Self::Refused(reason),
            _ => Self::Failed(reason),
        }
    }

    fn words(self) -> (&'static str, String) {
        match self {
            Self::Done => ("done", String::new()),
            Self::Refused(reason) => ("refused", reason.to_string()),
            Self::Failed(reason) => ("failed", reason.to_string()),
        }
    }
}

/// The agent that a call turned out to be of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Asker {
    pub agent: Arc<str>,
    pub workspace: Arc<str>,
}

/// One call, once it was answered.
#[derive(Debug, Clone, Copy)]
pub struct Call<'a> {
    pub operation: Operation,
    /// None if its credential was not accepted.
    pub asker: Option<&'a Asker>,
    pub client: Option<&'a Client>,
    pub outcome: Outcome,
    pub took: Duration,
    /// Of the answer, for MCP.
    pub bytes: usize,
}

/// In milliseconds. The last bucket is for what takes longer.
pub(super) const UNDER: [u64; 12] = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000];
pub(super) type Times = [i64; UNDER.len() + 1];

/// As the database has it.
pub(crate) fn surface_name(surface: Surface) -> &'static str {
    match surface {
        Surface::Mcp => "mcp",
        Surface::Cli => "cli",
        // The others are not counted here.
        Surface::Api | Surface::Web | Surface::Job => "api",
    }
}

fn bucket(took: Duration) -> usize {
    UNDER.partition_point(|under| took.as_micros() >= u128::from(*under) * 1000)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CallKey {
    operation: Operation,
    client: Option<Client>,
    outcome: Outcome,
}

#[derive(Debug, Clone, Copy, Default)]
struct Calls {
    calls: i64,
    bytes: i64,
    largest: i64,
}

impl Calls {
    fn add(&mut self, other: Self) {
        self.calls += other.calls;
        self.bytes += other.bytes;
        self.largest = self.largest.max(other.largest);
    }
}

#[derive(Default)]
struct Counts {
    calls: HashMap<CallKey, Calls>,
    times: HashMap<Operation, Times>,
    refusals: HashMap<(Asker, Operation, Reason), i64>,
    clients: HashSet<(Asker, Surface, Client)>,
}

/// The one for `key`, unless it would be new past the bound.
fn within<K: Eq + std::hash::Hash, V: Default>(map: &mut HashMap<K, V>, key: K) -> Option<&mut V> {
    let full = map.len() >= MAX_KEYS && !map.contains_key(&key);
    (!full).then(|| map.entry(key).or_default())
}

pub struct Counting {
    on: bool,
    counts: Mutex<Counts>,
    /// The client that each agent said it was as it opened MCP. None: it never said.
    mcp: Mutex<HashMap<Arc<str>, Option<Client>>>,
    /// The clients of a day that have a name of their own in the database.
    named: Mutex<(i64, HashSet<Client>)>,
    /// The day that old hours were last added up in.
    added_up: AtomicI64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Counting {
    pub fn new(on: bool) -> Self {
        Self {
            on,
            counts: Mutex::default(),
            mcp: Mutex::default(),
            named: Mutex::default(),
            added_up: AtomicI64::default(),
        }
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Whether this is the first time that it is asked in this day.
    pub(super) fn first_today(&self, day: i64) -> bool {
        self.added_up.swap(day, Ordering::Relaxed) != day
    }

    pub fn call(&self, call: Call) {
        if !self.on {
            return;
        }
        let bytes = i64::try_from(call.bytes).unwrap_or(i64::MAX);
        let key = CallKey {
            operation: call.operation,
            client: call.client.cloned(),
            outcome: call.outcome,
        };
        let mut counts = lock(&self.counts);
        if let Some(calls) = within(&mut counts.calls, key) {
            calls.add(Calls {
                calls: 1,
                bytes,
                largest: bytes,
            });
        }
        if let Some(times) = within(&mut counts.times, call.operation) {
            times[bucket(call.took)] += 1;
        }
        let Some(asker) = call.asker else { return };
        if let Outcome::Refused(reason) | Outcome::Failed(reason) = call.outcome
            && let Some(calls) = within(
                &mut counts.refusals,
                (asker.clone(), call.operation, reason),
            )
        {
            *calls += 1;
        }
        if let Some(client) = call.client {
            Self::seen(&mut counts, asker, call.operation.surface, client);
        }
    }

    fn seen(counts: &mut Counts, asker: &Asker, surface: Surface, client: &Client) {
        if counts.clients.len() < MAX_KEYS {
            let seen = (asker.clone(), surface, client.clone());
            counts.clients.insert(seen);
        }
    }

    /// An agent opened MCP and said what with. Its next calls are of that client, since they do not say.
    pub fn opened_mcp(&self, asker: &Asker, client: Client) {
        if !self.on {
            return;
        }
        Self::seen(&mut lock(&self.counts), asker, Surface::Mcp, &client);
        self.remember(asker, Some(client));
    }

    fn remember(&self, asker: &Asker, client: Option<Client>) {
        let mut mcp = lock(&self.mcp);
        if mcp.len() >= MAX_KEYS {
            // It is asked for again.
            mcp.clear();
        }
        mcp.insert(asker.agent.clone(), client);
    }

    fn take(&self) -> Counts {
        std::mem::take(&mut lock(&self.counts))
    }

    fn put_back(&self, counts: Counts) {
        let mut now = lock(&self.counts);
        for (key, calls) in counts.calls {
            if let Some(there) = within(&mut now.calls, key) {
                there.add(calls);
            }
        }
        for (key, times) in counts.times {
            if let Some(there) = within(&mut now.times, key) {
                there.iter_mut().zip(times).for_each(|(a, b)| *a += b);
            }
        }
        for (key, calls) in counts.refusals {
            if let Some(there) = within(&mut now.refusals, key) {
                *there += calls;
            }
        }
        now.clients.extend(counts.clients);
    }
}

/// The client that an agent opened MCP with, since its calls need not say. After a restart it is in the
/// database, and asked for once.
pub(crate) fn mcp_client(app: &App, asker: &Asker) -> Result<Option<Client>> {
    let counting = app.counting();
    if !counting.on {
        return Ok(None);
    }
    if let Some(known) = lock(&counting.mcp).get(&asker.agent) {
        return Ok(known.clone());
    }
    let client = app.platform_read(|connection| {
        let found = connection
            .prepare_cached(
                "SELECT client, version FROM overview_agent_clients
                 WHERE agent_id = ?1 AND surface = 'mcp' ORDER BY last_hour DESC LIMIT 1",
            )?
            .query_row([&*asker.agent], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .optional()?;
        Ok(found.and_then(|(name, version)| Client::new(&name, &version)))
    })?;
    counting.remember(asker, client.clone());
    Ok(client)
}

/// Where a handler leaves whose request it is, for who counts it around the handler.
#[derive(Debug, Clone, Default)]
pub struct Found(Arc<OnceLock<Asker>>);

impl Found {
    pub fn set(&self, asker: Asker) {
        let _ = self.0.set(asker);
    }

    pub fn get(&self) -> Option<&Asker> {
        self.0.get()
    }
}

/// Adds the calls since the last time to the database. The server calls it every minute and as it stops.
pub fn flush(app: &App) -> Result<()> {
    flush_at(app, hour_now())
}

pub(super) fn flush_at(app: &App, hour: i64) -> Result<()> {
    let counting = app.counting();
    let counts = counting.take();
    if counts.times.is_empty() && counts.clients.is_empty() {
        return Ok(());
    }
    // Held to the end: two at once would each let as many in.
    let mut named = lock(&counting.named);
    let day = hour.div_euclid(24);
    let written = app.platform_write(|tx| {
        if named.0 != day {
            *named = (day, clients_of(tx, day)?);
        }
        let mut names = named.1.clone();
        for (asker, surface, client) in &counts.clients {
            keep_client(tx, hour, asker, *surface, client, &mut names)?;
        }
        keep_calls(tx, hour, &counts.calls, &names)?;
        keep_times(tx, hour, &counts.times)?;
        keep_refusals(tx, hour, &counts.refusals)?;
        Ok(names)
    });
    match written {
        Ok(names) => {
            named.1 = names;
            Ok(())
        }
        Err(error) => {
            counting.put_back(counts);
            Err(error)
        }
    }
}

fn clients_of(connection: &Connection, day: i64) -> Result<HashSet<Client>> {
    let clients = super::super::query_all(
        connection,
        "SELECT DISTINCT client, version FROM overview_calls WHERE hour BETWEEN ?1 AND ?1 + 23",
        [day * 24],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    let clients = clients.iter();
    Ok(clients
        .filter_map(|(name, version)| Client::new(name, version))
        .collect())
}

/// Notes a client of an agent, and gives it a name of its own among the `names` of the day if there is room.
fn keep_client(
    tx: &PlatformTx,
    hour: i64,
    asker: &Asker,
    surface: Surface,
    client: &Client,
    names: &mut HashSet<Client>,
) -> Result<()> {
    let again = tx
        .prepare_cached(
            "UPDATE overview_agent_clients SET last_hour = ?5
             WHERE agent_id = ?1 AND surface = ?2 AND client = ?3 AND version = ?4",
        )?
        .execute((
            &*asker.agent,
            surface_name(surface),
            &*client.name,
            &*client.version,
            hour,
        ))?;
    if again == 0 {
        let today: i64 = tx
            .prepare_cached(
                "SELECT count(*) FROM overview_agent_clients WHERE agent_id = ?1 AND first_hour >= ?2",
            )?
            .query_row((&*asker.agent, hour - hour.rem_euclid(24)), |row| row.get(0))?;
        if today >= CLIENTS_OF_AN_AGENT {
            return Ok(());
        }
        tx.prepare_cached(
            "INSERT INTO overview_agent_clients
                 (agent_id, surface, client, version, workspace_id, first_hour, last_hour)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
        )?
        .execute((
            &*asker.agent,
            surface_name(surface),
            &*client.name,
            &*client.version,
            &*asker.workspace,
            hour,
        ))?;
    }
    if names.len() < CLIENTS_A_DAY {
        names.insert(client.clone());
    }
    Ok(())
}

fn keep_calls(
    tx: &PlatformTx,
    hour: i64,
    calls: &HashMap<CallKey, Calls>,
    names: &HashSet<Client>,
) -> Result<()> {
    let mut rows: i64 = tx
        .prepare_cached("SELECT count(*) FROM overview_calls WHERE hour = ?1")?
        .query_row([hour], |row| row.get(0))?;
    let mut add = tx.prepare_cached(
        "UPDATE overview_calls SET calls = calls + ?8, bytes = bytes + ?9, largest = max(largest, ?10)
         WHERE hour = ?1 AND surface = ?2 AND operation = ?3 AND client = ?4 AND version = ?5
           AND outcome = ?6 AND reason = ?7",
    )?;
    let mut begin = tx.prepare_cached(
        "INSERT INTO overview_calls
             (hour, surface, operation, client, version, outcome, reason, calls, bytes, largest)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    for (key, calls) in calls {
        let client = key.client.clone().map(|client| match &client {
            known if names.contains(known) => client,
            _ => Client::other(),
        });
        let (outcome, reason) = key.outcome.words();
        let mut client = client.as_ref();
        let other = Client::other();
        loop {
            let (name, version) = client.map_or(("", ""), |c| (&*c.name, &*c.version));
            let row = (
                hour,
                surface_name(key.operation.surface),
                key.operation.name,
                name,
                version,
                outcome,
                &reason,
                calls.calls,
                calls.bytes,
                calls.largest,
            );
            if add.execute(row)? > 0 {
                break;
            }
            let anonymous = name.is_empty() || name == OTHER;
            if rows < ROWS_WITH_CLIENT || (anonymous && rows < ROWS_AN_HOUR) {
                begin.execute(row)?;
                rows += 1;
                break;
            }
            if anonymous {
                break;
            }
            client = Some(&other);
        }
    }
    Ok(())
}

/// One row for each operation, of which there is a fixed number.
fn keep_times(tx: &PlatformTx, hour: i64, times: &HashMap<Operation, Times>) -> Result<()> {
    for (operation, times) in times {
        add_times(
            tx,
            hour,
            surface_name(operation.surface),
            operation.name,
            times,
        )?;
    }
    Ok(())
}

pub(super) fn add_times(
    tx: &PlatformTx,
    hour: i64,
    surface: &str,
    operation: &str,
    times: &Times,
) -> Result<()> {
    let mut add = tx.prepare_cached(
        "INSERT INTO overview_times VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
         ON CONFLICT DO UPDATE SET
             under_1 = under_1 + excluded.under_1, under_2 = under_2 + excluded.under_2,
             under_5 = under_5 + excluded.under_5, under_10 = under_10 + excluded.under_10,
             under_20 = under_20 + excluded.under_20, under_50 = under_50 + excluded.under_50,
             under_100 = under_100 + excluded.under_100, under_200 = under_200 + excluded.under_200,
             under_500 = under_500 + excluded.under_500, under_1000 = under_1000 + excluded.under_1000,
             under_2000 = under_2000 + excluded.under_2000, under_5000 = under_5000 + excluded.under_5000,
             longer = longer + excluded.longer",
    )?;
    let mut values: Vec<&dyn rusqlite::ToSql> = vec![&hour, &surface, &operation];
    values.extend(times.iter().map(|count| count as &dyn rusqlite::ToSql));
    add.execute(&*values)?;
    Ok(())
}

fn keep_refusals(
    tx: &PlatformTx,
    hour: i64,
    refusals: &HashMap<(Asker, Operation, Reason), i64>,
) -> Result<()> {
    if refusals.is_empty() {
        return Ok(());
    }
    let mut rows: i64 = tx
        .prepare_cached("SELECT count(*) FROM overview_agent_refusals WHERE hour = ?1")?
        .query_row([hour], |row| row.get(0))?;
    let mut add = tx.prepare_cached(
        "UPDATE overview_agent_refusals SET calls = calls + ?6
         WHERE hour = ?1 AND agent_id = ?2 AND surface = ?3 AND operation = ?4 AND reason = ?5",
    )?;
    let mut own = tx.prepare_cached(
        "SELECT count(*) FROM overview_agent_refusals WHERE hour = ?1 AND agent_id = ?2",
    )?;
    let mut begin = tx.prepare_cached(
        "INSERT INTO overview_agent_refusals
             (hour, agent_id, surface, operation, reason, calls, workspace_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for ((asker, operation, reason), calls) in refusals {
        let reason = reason.to_string();
        let (agent, surface) = (&*asker.agent, surface_name(operation.surface));
        if add.execute((hour, agent, surface, operation.name, &reason, calls))? > 0 {
            continue;
        }
        let own: i64 = own.query_row((hour, agent), |row| row.get(0))?;
        if rows < REFUSALS_AN_HOUR && own < REFUSALS_OF_AN_AGENT {
            let workspace = &*asker.workspace;
            begin.execute((
                hour,
                agent,
                surface,
                operation.name,
                &reason,
                calls,
                workspace,
            ))?;
            rows += 1;
        }
    }
    Ok(())
}
