use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::Connection;
use tokio::sync::{broadcast, watch};

use crate::db::{Db, WriteTx};
use crate::service::throttle::Throttle;
use crate::service::usage::{Limits, Usage};
use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct Config {
    pub database: PathBuf,
    /// Mark cookies `Secure`. On when the public URL is https.
    pub secure_cookies: bool,
    /// Take the client's address from the last `X-Forwarded-For` entry.
    pub trust_proxy: bool,
    /// Where who is suspended can appeal: an email address, a link, or a few words.
    pub contact: Option<String>,
    pub limits: Limits,
}

impl Config {
    pub fn new(database: impl Into<PathBuf>) -> Self {
        Self {
            database: database.into(),
            secure_cookies: false,
            trust_proxy: false,
            contact: None,
            limits: Limits::default(),
        }
    }
}

/// What every service function takes. Cheap to clone.
#[derive(Clone)]
pub struct App(Arc<Inner>);

struct Inner {
    config: Config,
    db: Db,
    /// The id of each workspace that just got events. Only a wake-up: listeners read the events
    /// themselves from the log, so one that lags or reconnects cannot miss any.
    changes: broadcast::Sender<Arc<str>>,
    shutdown: watch::Sender<bool>,
    login_throttle: Throttle,
    usage: Usage,
}

impl App {
    pub fn open(config: Config) -> Result<Self> {
        Ok(Self(Arc::new(Inner {
            db: Db::open(&config.database)?,
            usage: Usage::new(config.limits),
            config,
            changes: broadcast::Sender::new(256),
            shutdown: watch::Sender::new(false),
            login_throttle: Throttle::default(),
        })))
    }

    pub fn config(&self) -> &Config {
        &self.0.config
    }

    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.0
            .db
            .read(f)
            .map_err(|error| self.say_whom_to_ask(error))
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

    pub(crate) fn usage(&self) -> &Usage {
        &self.0.usage
    }

    pub(crate) fn login_throttle(&self) -> &Throttle {
        &self.0.login_throttle
    }
}
