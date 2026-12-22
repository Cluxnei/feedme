use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::Connection;
use tokio::sync::{broadcast, watch};

use crate::db::{Db, WriteTx};
use crate::service::throttle::Throttle;
use crate::service::usage::{Limits, Usage};
use crate::{Error, Result};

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
    /// Of the tokens that a person asks for, by their id.
    token_throttle: Throttle,
    /// Of the one-time codes that an address tries.
    code_throttle: Throttle,
    /// How many event streams each identity holds open now.
    streams: Mutex<HashMap<String, usize>>,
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
            token_throttle: Throttle::default(),
            code_throttle: Throttle::default(),
            streams: Mutex::default(),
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
