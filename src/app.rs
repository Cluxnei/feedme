use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::Connection;
use tokio::sync::{Semaphore, broadcast, watch};

use crate::db::{Db, WriteTx};
use crate::mcp::upload::Addresses;
use crate::service::throttle::Throttle;
use crate::store::{StorageConfig, Store};
use crate::{Error, Result};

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
        }
    }
}

/// The memory for files on their way in, all together. The container of docs/operations.md has 384 MB.
pub const UPLOADS_KB: u32 = 96 * 1024;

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
    upload_addresses: Addresses,
}

impl App {
    pub fn open(config: Config) -> Result<Self> {
        Ok(Self(Arc::new(Inner {
            store: config.storage.open().map_err(Error::internal)?,
            db: Db::open(&config.database)?,
            config,
            changes: broadcast::Sender::new(256),
            shutdown: watch::Sender::new(false),
            login_throttle: Throttle::default(),
            uploads: Arc::new(Semaphore::new(UPLOADS_KB as usize)),
            upload_addresses: Addresses::default(),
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
        self.0.db.read(f)
    }

    /// Runs `f` in one write transaction, then announces the events it recorded.
    pub fn write<T>(&self, f: impl FnOnce(&WriteTx) -> Result<T>) -> Result<T> {
        let (value, mut touched) = self.0.db.write(f)?;
        touched.sort_unstable();
        touched.dedup();
        for workspace_id in touched {
            // Fails only when nobody is listening.
            let _ = self.0.changes.send(workspace_id.into());
        }
        Ok(value)
    }

    /// Calls blocking service code from async code.
    pub async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&App) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let app = self.clone();
        tokio::task::spawn_blocking(move || f(&app))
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

    pub(crate) fn upload_addresses(&self) -> &Addresses {
        &self.0.upload_addresses
    }

    pub(crate) fn login_throttle(&self) -> &Throttle {
        &self.0.login_throttle
    }
}
