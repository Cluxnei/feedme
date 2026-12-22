//! What a command ends with when it does not succeed, and the exit codes, which are documented in
//! docs/cli.md and in `feedme --help`: do not renumber.

use serde_json::{Value, json};

pub const OTHER: u8 = 1;
/// Also what clap exits with.
pub const USAGE: u8 = 2;
pub const NOT_FOUND: u8 = 3;
pub const CONFLICT: u8 = 4;
pub const NOTHING_READY: u8 = 5;
pub const AUTH: u8 = 6;
pub const NETWORK: u8 = 7;

#[derive(Debug)]
pub struct Failure {
    pub exit: u8,
    /// `{"code", "message", …}`, as in the API. None when there is nothing to add to the exit code.
    pub error: Option<Value>,
}

pub type Result<T, E = Failure> = std::result::Result<T, E>;

impl Failure {
    pub fn new(exit: u8, code: &str, message: impl Into<String>) -> Self {
        let message: String = message.into();
        Self {
            exit,
            error: Some(json!({ "code": code, "message": message })),
        }
    }

    /// The same, saying which file it is about.
    pub fn in_file(mut self, file: &str) -> Self {
        let message = format!("{file}: {}", self.message());
        if let Some(error) = &mut self.error {
            error["message"] = message.into();
        }
        self
    }

    pub fn silent(exit: u8) -> Self {
        Self { exit, error: None }
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self::new(USAGE, "usage", message)
    }

    pub fn network(message: impl Into<String>) -> Self {
        Self::new(NETWORK, "network", message)
    }

    pub fn nothing_ready() -> Self {
        Self::new(NOTHING_READY, "nothing_ready", "no card is ready to claim")
    }

    /// The API's `error` object, or None if the answer was not from feedme.
    pub fn from_api(status: u16, error: Option<Value>) -> Self {
        let exit = match status {
            400 | 413 | 422 => USAGE,
            401 | 403 => AUTH,
            404 => NOT_FOUND,
            409 => CONFLICT,
            429 | 502..=504 => NETWORK,
            _ => OTHER,
        };
        match error {
            Some(error) => Self {
                exit,
                error: Some(error),
            },
            None => Self::new(
                if exit == NETWORK { NETWORK } else { OTHER },
                "unexpected_answer",
                format!("the server answered {status}, and not as feedme does: check the URL"),
            ),
        }
    }

    pub fn message(&self) -> &str {
        let message = self
            .error
            .as_ref()
            .and_then(|error| error["message"].as_str());
        message.unwrap_or_default()
    }

    /// Whether it is the conflict of an edit made on an old version.
    pub fn is_stale(&self) -> bool {
        let error = self.error.as_ref();
        self.exit == CONFLICT && error.is_some_and(|error| error["current_version"].is_i64())
    }

    /// Adds what to do about it.
    pub fn hint(mut self, hint: &str) -> Self {
        let message = format!("{}. {hint}", self.message());
        if let Some(error) = &mut self.error {
            error["message"] = message.into();
        }
        self
    }
}
