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

const NONE_IN_TIME: &str = "no card became ready in time";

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

    /// The same, after having waited for one with `--wait --timeout`.
    pub fn none_in_time() -> Self {
        Self::new(NOTHING_READY, "nothing_ready", NONE_IN_TIME)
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

    /// What to do about a refusal of the server, whose words are the same for every surface and so name no
    /// command. Only for the text: with --json, the error is the API's as it is.
    pub fn next(&self) -> Option<&'static str> {
        let message = self.message();
        let ends = |what: &str| self.exit == NOT_FOUND && message == format!("{what} not found");
        let error = self.error.as_ref();
        let reason = error.and_then(|error| error["reason"].as_str());
        Some(match self.exit {
            _ if ends("card") => "`feedme card list` or `feedme search WORDS` finds its key",
            _ if ends("page") => "`feedme page list` or `feedme search WORDS` finds its slug",
            _ if ends("board") => "`feedme board list` has them all",
            _ if ends("canvas") => "`feedme canvas list` has them all",
            _ if ends("frame") => {
                "`feedme frame list CANVAS` or `feedme search WORDS` finds its id"
            }
            _ if reason == Some("canvas_archived") => {
                "`feedme canvas unarchive CANVAS` brings it back, with its frames"
            }
            _ if reason == Some("frame_archived") => {
                "`feedme frame unarchive FRAME` brings it back"
            }
            _ if reason == Some("frame_history_full") => {
                "`feedme frame create` publishes it as a new one, and `feedme frame archive` puts this one away"
            }
            _ if ends("project") => "`feedme project list` has them all",
            _ if reason == Some("which_project") => {
                "here that is --project SLUG, or FEEDME_PROJECT for every command"
            }
            _ if reason == Some("which_board") => "with --project SLUG, its name will do too",
            _ if reason == Some("project_archived") => {
                "`feedme project unarchive PROJECT` brings it back, with its boards, pages and canvases"
            }
            _ if ends("column") => {
                "`feedme board list` shows each board's columns; `feedme column create` adds one"
            }
            CONFLICT if message.starts_with("you have no claim on ") => {
                "`feedme card claim CARD` takes it, if nobody else has it"
            }
            CONFLICT if message.ends_with(" is done") => {
                "nothing, unless there is more to do: `feedme card move CARD COLUMN` opens it again"
            }
            // An edit of a card that somebody holds says what to do by itself.
            CONFLICT
                if message.contains(" is blocked by ")
                    || message.contains(" is claimed by ")
                        && !message.contains("only the holder") =>
            {
                "`feedme card claim --next` takes one that is ready; `feedme card list --ready` shows them"
            }
            AUTH if message.starts_with("this code does not work") => {
                "ask for a new one. `feedme whoami` says whether you are signed in already"
            }
            NOTHING_READY if message == NONE_IN_TIME => {
                "`feedme card list` shows what the cards wait for"
            }
            NOTHING_READY => {
                "add --wait to wait for one; `feedme card list` shows what the others wait for"
            }
            _ => return None,
        })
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
