use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::Connection;
use tokio::sync::{Semaphore, broadcast, watch};

use crate::db::watch::{Settings, Watches};
use crate::db::{Db, WriteTx};
use crate::mcp::upload::Addresses;
use crate::service::attachments::Policy;
use crate::service::attachments::scanner::{Scanner, ScannerConfig};
use crate::service::database;
use crate::service::overview::Counting;
use crate::service::throttle::Throttle;
use crate::service::usage::{Limits, Usage};
use crate::store::{StorageConfig, Store};
use crate::{Error, Result, operation};

/// The most event streams one identity (a token or a session) may hold open at once. A page opens a
/// few; this is well above that, and keeps one caller from tying up connections and the readers they
/// each wake on. In memory, like the login throttle: a restart forgetting them is fine.
const MAX_STREAMS_PER_IDENTITY: usize = 20;

#[derive(Debug, Clone)]
pub struct Config {
    pub database: PathBuf,
    /// Mark cookies `Secure`. On when the public URL is https.
    pub secure_cookies: bool,
    /// Take the client's address from the last `X-Forwarded-For` entry.
    pub trust_proxy: bool,
    /// The most bytes of one attached file.
    pub max_file: u64,
    /// The most bytes of all the files of a workspace.
    pub max_files_total: u64,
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
    /// With the files in a directory beside the database.
    pub fn new(database: impl Into<PathBuf>) -> Self {
        let database = database.into();
        Self {
            storage: StorageConfig::Directory(database.with_file_name("files")),
            keep_removed_days: 30,
            database,
            secure_cookies: false,
            trust_proxy: false,
            max_file: 10 * 1024 * 1024,
            max_files_total: 1024 * 1024 * 1024,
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
    db: Db,
    store: Box<dyn Store>,
    /// The id of each workspace that just got events. Only a wake-up: listeners read the events
    /// themselves from the log, so one that lags or reconnects cannot miss any.
    changes: broadcast::Sender<Arc<str>>,
    shutdown: watch::Sender<bool>,
    login_throttle: Throttle,
    /// A permit for each KB of the files being received, which are in memory until they are saved.
    uploads: Arc<Semaphore>,
    /// The share of each identity that is using it.
    upload_shares: Mutex<HashMap<String, Arc<Semaphore>>>,
    upload_addresses: Addresses,
    usage: Usage,
    watches: Watches,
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
    pub fn open(config: Config) -> Result<Self> {
        let watches = Watches::new(config.watch);
        Ok(Self(Arc::new(Inner {
            store: config.storage.open().map_err(Error::internal)?,
            db: Db::open(&config.database, watches.file(database::FILE))?,
            watches,
            usage: Usage::new(config.limits),
            scanner: config.scanner.clone().map(Scanner::new),
            counting: Counting::new(config.overview),
            config,
            changes: broadcast::Sender::new(256),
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

    /// Never inside `read` or `write`: it may take long, and there is one writer.
    pub fn store(&self) -> &dyn Store {
        &*self.0.store
    }

    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.0
            .db
            .read(f)
            .map_err(|error| self.say_whom_to_ask(error))
    }

    /// See `Db::log_waiting`.
    pub(crate) fn log_waiting(&self) -> Option<u64> {
        self.0.db.log_waiting()
    }

    /// Runs `f` in one write transaction, then announces the events it recorded.
    pub fn write<T>(&self, f: impl FnOnce(&WriteTx) -> Result<T>) -> Result<T> {
        let (value, committed) = self
            .0
            .db
            .write(f)
            .map_err(|error| self.say_whom_to_ask(error))?;
        for (actor, workspace_id) in &committed.changes {
            self.usage().wrote(actor, workspace_id);
        }
        let mut touched = committed.touched;
        touched.sort_unstable();
        touched.dedup();
        for workspace_id in touched {
            // Fails only when nobody is listening.
            let _ = self.0.changes.send(workspace_id.into());
        }
        Ok(value)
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

    pub fn changes(&self) -> broadcast::Receiver<Arc<str>> {
        self.0.changes.subscribe()
    }

    /// Ends the open event streams, which would otherwise hold a graceful shutdown up.
    pub fn shut_down(&self) {
        self.0.shutdown.send_replace(true);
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
