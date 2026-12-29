use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::Connection;
use tokio::sync::{Semaphore, broadcast, watch};

use crate::db::watch::{Settings, Watches};
use crate::db::workspaces::{self, Stamp, Workspaces};
use crate::db::{Db, Decided, Home, PlatformTx, WriteTx};
use crate::mcp::upload::Addresses;
use crate::service::attachments::Policy;
use crate::service::attachments::scanner::{Scanner, ScannerConfig};
use crate::service::database;
use crate::service::overview::Counting;
use crate::service::tasks::{self, Released};
use crate::service::throttle::Throttle;
use crate::service::upkeep::Upkeep;
use crate::service::usage::{Limits, Usage};
use crate::service::{Access, Actor, Role};
use crate::store::{StorageConfig, Store};
use crate::{Error, Result, operation, split};

/// The most event streams one identity (a token or a session) may hold open at once. A page opens a
/// few; this is well above that, and keeps one caller from tying up connections and the readers they
/// each wake on. In memory, like the login throttle: a restart forgetting them is fine.
const MAX_STREAMS_PER_IDENTITY: usize = 20;

#[derive(Debug, Clone)]
pub struct Config {
    /// The database of 1.x, or where it would be. Everything is in its folder: `platform.db`, and the workspaces'
    /// files in `workspaces`.
    pub database: PathBuf,
    /// How many of those are open at once, and for how long.
    pub workspaces: workspaces::Limits,
    /// Mark cookies `Secure`. On when the public URL is https.
    pub secure_cookies: bool,
    /// Take the client's address from the last `X-Forwarded-For` entry.
    pub trust_proxy: bool,
    /// The most bytes of one attached file.
    pub max_file: u64,
    /// The most bytes of all the files of a workspace.
    pub max_files_total: u64,
    /// The most bytes of all the frames of a workspace's canvases, with every version of each.
    pub max_canvases_total: u64,
    /// Where the bytes of files are.
    pub storage: StorageConfig,
    /// How long the bytes of a removed file stay, for a database that is restored to know them.
    pub keep_removed_days: u32,
    /// Where who is suspended can appeal: an email address, a link, or a few words.
    pub contact: Option<String>,
    pub limits: Limits,
    /// Whether what the database does is counted, and what the log is told of.
    pub watch: Settings,
    /// Which files are taken.
    pub files: Policy,
    /// The antivirus that sees every file first, if there is one.
    pub scanner: Option<ScannerConfig>,
    /// Count how agents use the instance, for its admins (`service::overview`). It stays in the database.
    pub overview: bool,
}

impl Config {
    /// With the attached files in a directory there too.
    pub fn new(database: impl Into<PathBuf>) -> Self {
        let database = database.into();
        Self {
            storage: StorageConfig::Directory(database.with_file_name("files")),
            keep_removed_days: 30,
            workspaces: workspaces::Limits::default(),
            database,
            secure_cookies: false,
            trust_proxy: false,
            max_file: 10 * 1024 * 1024,
            max_files_total: 1024 * 1024 * 1024,
            max_canvases_total: 256 * 1024 * 1024,
            contact: None,
            limits: Limits::default(),
            watch: Settings::default(),
            files: Policy::default(),
            scanner: None,
            overview: true,
        }
    }
}

/// The memory for files on their way in, all together. The container of docs/operations.md has 384 MB.
pub const UPLOADS_KB: u32 = 96 * 1024;

/// How much of it one identity can hold: enough for a comment with all its images, and never all there is,
/// or one that sends slowly would keep everybody else waiting.
pub const UPLOADS_KB_EACH: u32 = UPLOADS_KB / 2;

/// What every service function takes. Cheap to clone.
#[derive(Clone)]
pub struct App(Arc<Inner>);

struct Inner {
    config: Config,
    home: Home,
    platform: Db,
    workspaces: Workspaces,
    upkeep: Upkeep,
    store: Box<dyn Store>,
    /// By the id of each workspace that somebody is watching: tells that something happened there. Only a
    /// wake-up: listeners read the events themselves from the log, so one that lags or reconnects cannot miss any.
    changes: Mutex<HashMap<String, broadcast::Sender<()>>>,
    shutdown: watch::Sender<bool>,
    login_throttle: Throttle,
    /// A permit for each KB of the files being received, which are in memory until they are saved.
    uploads: Arc<Semaphore>,
    /// The share of each identity that is using it.
    upload_shares: Mutex<HashMap<String, Arc<Semaphore>>>,
    upload_addresses: Addresses,
    usage: Usage,
    watches: Arc<Watches>,
    scanner: Option<Scanner>,
    counting: Counting,
    /// Of the tokens that a person asks for, by their id.
    token_throttle: Throttle,
    /// Of the one-time codes that an address tries.
    code_throttle: Throttle,
    /// How many event streams each identity holds open now.
    streams: Mutex<HashMap<String, usize>>,
}

impl App {
    /// Opens an instance: converts a database of 1.x if that is what there is, and makes a new one if there is
    /// nothing. The workspaces' files are opened, and brought to this version, when they are needed.
    pub fn open(config: Config) -> Result<Self> {
        let home = Home::new(&config.database);
        let watches = Arc::new(Watches::new(config.watch));
        let platform = home.alone(|| {
            split::convert_if_needed(&home)?;
            home.open_platform()
        })?;
        Ok(Self(Arc::new(Inner {
            store: config.storage.open().map_err(Error::internal)?,
            workspaces: Workspaces::new(home.workspaces(), home.undo(), config.workspaces)
                .watched(watches.clone()),
            platform: platform.watched(watches.file(database::FILE)),
            watches,
            home,
            upkeep: Upkeep::default(),
            usage: Usage::new(config.limits),
            scanner: config.scanner.clone().map(Scanner::new),
            counting: Counting::new(config.overview),
            config,
            changes: Mutex::default(),
            shutdown: watch::Sender::new(false),
            login_throttle: Throttle::default(),
            uploads: Arc::new(Semaphore::new(UPLOADS_KB as usize)),
            upload_shares: Mutex::default(),
            upload_addresses: Addresses::default(),
            token_throttle: Throttle::default(),
            code_throttle: Throttle::default(),
            streams: Mutex::default(),
        })))
    }

    pub fn config(&self) -> &Config {
        &self.0.config
    }

    /// Never inside a transaction: it may take long, and there is one writer.
    pub fn store(&self) -> &dyn Store {
        &*self.0.store
    }

    pub(crate) fn home(&self) -> &Home {
        &self.0.home
    }

    pub fn workspaces(&self) -> &Workspaces {
        &self.0.workspaces
    }

    pub(crate) fn upkeep(&self) -> &Upkeep {
        &self.0.upkeep
    }

    /// Runs `f` on a snapshot of a workspace's file, for somebody who has at least the role `needed` there.
    pub fn read<T>(
        &self,
        actor: &Actor,
        slug: &str,
        needed: Role,
        f: impl FnOnce(&Connection, &Access) -> Result<T>,
    ) -> Result<T> {
        let access = self.authorize(actor, slug, needed)?;
        self.0
            .workspaces
            .read(&access.workspace.id, |db| f(db, &access))
    }

    /// Runs `f` in one write transaction of a workspace's file, for somebody who has at least the role `needed`
    /// there, then announces the events it recorded.
    pub fn write<T>(
        &self,
        actor: &Actor,
        slug: &str,
        needed: Role,
        f: impl FnOnce(&WriteTx, &Access) -> Result<T>,
    ) -> Result<T> {
        let id = self.authorize(actor, slug, needed)?.workspace.id;
        // Asked again once this is the only writer, and at the end: they may have waited, or taken long.
        let again = || {
            let access = self.authorize(actor, slug, needed)?;
            match access.workspace.id == id {
                true => Ok(access),
                false => Err(Error::NotFound("workspace")),
            }
        };
        let (value, committed) = self.0.workspaces.write(
            &id,
            |tx| {
                let access = again()?;
                tx.remember(&access.who)?;
                let value = f(tx, &access)?;
                Ok((value, (tx.recorded.get(), tx.changes.take())))
            },
            || again().map(drop),
        )?;
        self.announce(&id, committed);
        Ok(value)
    }

    fn authorize(&self, actor: &Actor, slug: &str, needed: Role) -> Result<Access> {
        self.platform_read(|db| Access::require(db, actor, slug, needed))
    }

    fn announce(&self, workspace_id: &str, (recorded, changes): (bool, Vec<Actor>)) {
        for actor in &changes {
            self.usage().wrote(actor, workspace_id);
        }
        if recorded {
            self.wake(workspace_id);
        }
    }

    /// Reads who there is and what they may do. Content is not there.
    pub(crate) fn platform_read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.0
            .platform
            .read(f)
            .map_err(|error| self.say_whom_to_ask(error))
    }

    /// See `Db::log_waiting`. Of the platform's file.
    pub(crate) fn log_waiting(&self) -> Option<u64> {
        self.0.platform.log_waiting()
    }

    /// Runs `f` in one write transaction of the platform. What it decided holds when this returns, and the
    /// workspaces' files say so too, unless one cannot be written to now: `tasks`.
    pub(crate) fn platform_write<T>(&self, f: impl FnOnce(&PlatformTx) -> Result<T>) -> Result<T> {
        self.platform_write_told(f).map(|(value, _)| value)
    }

    /// `platform_write`, and what came of the cards that it had agents let go of. Those of a workspace whose file is
    /// busy or damaged are not in it: they are let go of later.
    pub(crate) fn platform_write_told<T>(
        &self,
        f: impl FnOnce(&PlatformTx) -> Result<T>,
    ) -> Result<(T, Released)> {
        let (value, decided) = self.decide(f)?;
        Ok((value, self.follow(decided)))
    }

    /// The first half of `platform_write`, for who has something to do in between.
    pub(crate) fn decide<T>(
        &self,
        f: impl FnOnce(&PlatformTx) -> Result<T>,
    ) -> Result<(T, Decided)> {
        let (value, decided) = self
            .0
            .platform
            .write_platform(f)
            .map_err(|error| self.say_whom_to_ask(error))?;
        for (actor, workspace_id) in &decided.changes {
            self.usage().wrote(actor, workspace_id);
        }
        Ok((value, decided))
    }

    /// The second half: the decision holds already, so nothing here is a reason to say that it failed.
    pub(crate) fn follow(&self, decided: Decided) -> Released {
        let mut released = Released::new();
        for (workspace, task) in &decided.tasks {
            match tasks::settle(self, workspace, Some(task)) {
                Ok(done) => released.extend(done.unwrap_or_default()),
                Err(error) => {
                    tracing::warn!("workspace {workspace} hears of a change later: {error}");
                }
            }
        }
        for workspace in &decided.touched {
            if !decided.tasks.iter().any(|(with, _)| with == workspace) {
                self.0.workspaces.wait_for_writers(workspace);
            }
            self.wake(workspace);
        }
        released
    }

    /// Reads the file of a workspace for the server itself, which acts for nobody. Only for what is listed in
    /// tests/files.rs.
    pub(crate) fn upkeep_read<T>(
        &self,
        workspace_id: &str,
        f: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        self.0.workspaces.read(workspace_id, f)
    }

    /// `upkeep_read`, to write.
    pub(crate) fn upkeep_write<T>(
        &self,
        workspace_id: &str,
        f: impl FnOnce(&WriteTx) -> Result<T>,
    ) -> Result<T> {
        let (value, committed) = self.0.workspaces.write(
            workspace_id,
            |tx| {
                let value = f(tx)?;
                Ok((value, (tx.recorded.get(), tx.changes.take())))
            },
            || Ok(()),
        )?;
        self.announce(workspace_id, committed);
        Ok(value)
    }

    /// For `tasks` alone.
    pub(crate) fn settle_in<T>(
        &self,
        workspace_id: &str,
        f: impl FnOnce(&WriteTx) -> Result<T>,
    ) -> Result<T> {
        self.0.workspaces.settle(workspace_id, f)
    }

    /// Whatever refused, the service layer included, knows the database and not the configuration.
    fn say_whom_to_ask(&self, mut error: Error) -> Error {
        if let Error::Suspended(notice) = &mut error {
            notice.contact.clone_from(&self.0.config.contact);
        }
        error
    }

    /// Calls blocking service code from async code.
    pub async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&App) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let app = self.clone();
        let operation = operation::current();
        tokio::task::spawn_blocking(move || operation::during(operation, || f(&app)))
            .await
            .map_err(Error::internal)?
    }

    /// Hears that something happened in a workspace, from now on.
    pub fn changes(&self, workspace_id: &str) -> broadcast::Receiver<()> {
        let changes = &self.0.changes;
        let mut changes = changes.lock().unwrap_or_else(PoisonError::into_inner);
        let watched = changes.entry(workspace_id.to_owned());
        // One is enough: whoever misses some is told that they did, and looks.
        watched
            .or_insert_with(|| broadcast::Sender::new(1))
            .subscribe()
    }

    fn wake(&self, workspace_id: &str) {
        let changes = &self.0.changes;
        let mut changes = changes.lock().unwrap_or_else(PoisonError::into_inner);
        // Fails only when nobody is listening any more.
        if let Some(watched) = changes.get(workspace_id)
            && watched.send(()).is_err()
        {
            changes.remove(workspace_id);
        }
    }

    /// Whether a workspace's file was written to since, without opening it.
    pub(crate) fn stamp(&self, workspace_id: &str) -> Stamp {
        self.0.workspaces.stamp(workspace_id)
    }

    /// Ends the open event streams, which would otherwise hold a graceful shutdown up.
    pub fn shut_down(&self) {
        self.0.shutdown.send_replace(true);
    }

    pub(crate) fn is_stopping(&self) -> bool {
        *self.0.shutdown.borrow()
    }

    pub fn shutdown_signal(&self) -> watch::Receiver<bool> {
        self.0.shutdown.subscribe()
    }

    pub(crate) fn uploads(&self) -> &Arc<Semaphore> {
        &self.0.uploads
    }

    pub(crate) fn upload_share(&self, identity: &str) -> Arc<Semaphore> {
        let shares = &self.0.upload_shares;
        let mut shares = shares.lock().unwrap_or_else(PoisonError::into_inner);
        // Only here is another one made, so one that nobody else has is not in use.
        shares.retain(|_, share| Arc::strong_count(share) > 1);
        let share = || Arc::new(Semaphore::new(UPLOADS_KB_EACH as usize));
        shares
            .entry(identity.to_owned())
            .or_insert_with(share)
            .clone()
    }

    pub(crate) fn upload_addresses(&self) -> &Addresses {
        &self.0.upload_addresses
    }

    /// What is counted of the database. See `service::database`.
    pub(crate) fn watches(&self) -> &Watches {
        &self.0.watches
    }

    pub(crate) fn usage(&self) -> &Usage {
        &self.0.usage
    }

    pub fn scanner(&self) -> Option<&Scanner> {
        self.0.scanner.as_ref()
    }

    pub(crate) fn counting(&self) -> &Counting {
        &self.0.counting
    }

    pub(crate) fn login_throttle(&self) -> &Throttle {
        &self.0.login_throttle
    }

    pub(crate) fn token_throttle(&self) -> &Throttle {
        &self.0.token_throttle
    }

    pub(crate) fn code_throttle(&self) -> &Throttle {
        &self.0.code_throttle
    }

    /// Takes a place for one more event stream of `identity` (an agent or a person, keyed by who it
    /// is and not by the secret, so all of one agent's tokens or one person's sessions share the
    /// limit), or refuses it when that identity already holds the most it may. The returned guard
    /// gives the place back when the stream ends, however it ends.
    pub(crate) fn open_stream(&self, identity: &str) -> Result<StreamGuard> {
        let mut streams = self
            .0
            .streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let held = streams.entry(identity.to_owned()).or_insert(0);
        if *held >= MAX_STREAMS_PER_IDENTITY {
            return Err(Error::TooManyStreams {
                max: MAX_STREAMS_PER_IDENTITY,
            });
        }
        *held += 1;
        Ok(StreamGuard {
            app: self.clone(),
            identity: identity.to_owned(),
        })
    }
}

/// Holds a stream's place while it runs. Dropping it, when the connection ends for any reason, frees
/// the place and forgets an identity that holds none.
pub(crate) struct StreamGuard {
    app: App,
    identity: String,
}

impl Drop for StreamGuard {
    fn drop(&mut self) {
        let mut streams = self
            .app
            .0
            .streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let std::collections::hash_map::Entry::Occupied(mut entry) =
            streams.entry(self.identity.clone())
        {
            *entry.get_mut() -= 1;
            if *entry.get() == 0 {
                entry.remove();
            }
        }
    }
}
