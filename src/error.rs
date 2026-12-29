//! The one error type of the service layer. Each surface turns it into its own shape: JSON in
//! `api`, a page in `web`, a line on stderr in `cli`.

use crate::service::attachments;
use crate::service::attachments::Withheld;
use crate::service::board::boards::Refusal;
use crate::service::canvas;
use crate::service::projects;
use crate::service::suspensions::{self, Notice};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Also what a workspace you cannot see answers, so that its existence does not leak.
    #[error("{0} not found")]
    NotFound(&'static str),
    #[error("authentication required")]
    Unauthenticated,
    /// A request for the API or MCP without a bearer token.
    #[error("authentication required: no token was sent (Authorization: Bearer <token>)")]
    NoToken,
    /// Which of the two it is stays unsaid.
    #[error("authentication required: the token is unknown or revoked")]
    TokenRefused,
    #[error("{0}")]
    Forbidden(String),
    /// Who is asking, or the workspace they ask for, is suspended.
    #[error("{0}")]
    Suspended(Box<Notice>),
    /// The request could not be understood at all.
    #[error("{0}")]
    BadRequest(String),
    /// A field was understood and refused.
    #[error("{field}: {message}")]
    Invalid {
        field: &'static str,
        message: String,
    },
    /// A parameter that the request has no use for: whoever sent it believes that it did something.
    #[error("there is no parameter `{name}` here: {}", what_there_is(known))]
    UnknownParameter {
        name: String,
        known: Vec<&'static str>,
    },
    #[error("{0}")]
    Conflict(String),
    /// A rule of boards and columns.
    #[error(transparent)]
    Board(#[from] Refusal),
    /// A rule of projects.
    #[error(transparent)]
    Project(#[from] projects::Refusal),
    /// A rule of canvases and their frames.
    #[error(transparent)]
    Canvas(#[from] canvas::Refusal),
    /// A rule of what admins do about abuse.
    #[error(transparent)]
    Suspending(#[from] suspensions::Refusal),
    /// An edit made on a version that is no longer the current one.
    #[error("based on version {base}, but the current version is {current}")]
    Stale { base: i64, current: i64 },
    /// More bytes than one request may bring.
    #[error("{0}")]
    TooLarge(String),
    /// No room left for the workspace's files.
    #[error("{0}")]
    Full(String),
    /// A file that is not taken for what it is.
    #[error("{0}")]
    File(attachments::Refusal),
    /// A file whose bytes nobody gets.
    #[error("{0}")]
    Withheld(Withheld),
    /// The antivirus does not answer, and nothing is taken without it.
    #[error(
        "the server's antivirus does not answer, and no file is taken without it: try again later. \
         Everything else works"
    )]
    ScannerDown(#[source] anyhow::Error),
    /// The store of files does not do its part. Everything but the files goes on.
    #[error("the file storage is not available: try again later. Everything else works")]
    StorageDown(#[source] anyhow::Error),
    /// Too many are at work in this workspace at once, or in all of them.
    #[error("this workspace is busy: try again in a few seconds")]
    WorkspaceBusy,
    /// Its file cannot be read. The other workspaces go on.
    #[error(
        "this workspace cannot be opened now, and whoever runs this server has to look at it. Nothing you \
         sent was saved"
    )]
    WorkspaceUnavailable(#[source] anyhow::Error),
    #[error("too many requests: wait {retry_after} seconds, then go on")]
    RateLimited { retry_after: u64 },
    /// One agent or person has all the event streams open that it may.
    #[error("you have {max} event streams open, the most at once: close one to open another")]
    TooManyStreams { max: usize },
    #[error("internal error")]
    Internal(#[source] anyhow::Error),
}

/// `not_found:card`, or a code alone. See `Error::reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Reason {
    pub code: &'static str,
    pub about: &'static str,
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.about {
            "" => f.write_str(self.code),
            about => write!(f, "{}:{about}", self.code),
        }
    }
}

fn what_there_is(known: &[&str]) -> String {
    if known.is_empty() {
        "this request takes none".into()
    } else {
        format!("there are `{}`", known.join("`, `"))
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub fn invalid(field: &'static str, message: impl Into<String>) -> Self {
        Self::Invalid {
            field,
            message: message.into(),
        }
    }

    pub fn internal(error: impl Into<anyhow::Error>) -> Self {
        Self::Internal(error.into())
    }

    /// A stable, machine-readable name. Part of the API: do not rename.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound(_) => "not_found",
            Self::Unauthenticated | Self::NoToken | Self::TokenRefused => "unauthenticated",
            Self::Forbidden(_) => "forbidden",
            Self::Suspended(_) => "suspended",
            Self::BadRequest(_) => "bad_request",
            Self::Invalid { .. } | Self::UnknownParameter { .. } | Self::File(_) => "invalid",
            Self::Project(refusal) if refusal.field().is_some() => "invalid",
            Self::Canvas(refusal) if refusal.field().is_some() => "invalid",
            Self::Conflict(_)
            | Self::Board(_)
            | Self::Project(_)
            | Self::Canvas(_)
            | Self::Suspending(_)
            | Self::Stale { .. }
            | Self::Withheld(_) => "conflict",
            Self::ScannerDown(_) => "scanner_unavailable",
            Self::TooLarge(_) => "too_large",
            Self::Full(_) => "workspace_full",
            Self::StorageDown(_) => "storage_unavailable",
            Self::WorkspaceBusy | Self::WorkspaceUnavailable(_) => "workspace_unavailable",
            Self::RateLimited { .. } | Self::TooManyStreams { .. } => "rate_limited",
            Self::Internal(_) => "internal",
        }
    }

    /// Why, for the counts of `service::overview`: its code, and what it is about where the code alone does not
    /// say. Only words of this source, never of who asked, as its type has it.
    pub fn reason(&self) -> Reason {
        let about = match self {
            Self::NotFound(what) => what,
            Self::Invalid { field, .. } => field,
            // Its name is what somebody sent.
            Self::UnknownParameter { .. } => "query",
            Self::Stale { .. } => "version",
            Self::Board(refusal) => refusal.name(),
            Self::Project(refusal) => refusal.name(),
            Self::Canvas(refusal) => refusal.name(),
            Self::File(refusal) => refusal.code(),
            Self::Withheld(why) => why.as_str(),
            Self::TooManyStreams { .. } => "streams",
            _ => "",
        };
        Reason {
            code: self.code(),
            about,
        }
    }

    pub fn status(&self) -> u16 {
        match self {
            Self::NotFound(_) => 404,
            Self::Unauthenticated | Self::NoToken | Self::TokenRefused => 401,
            Self::Forbidden(_) | Self::Suspended(_) => 403,
            Self::BadRequest(_) => 400,
            Self::Invalid { .. } | Self::UnknownParameter { .. } | Self::File(_) => 422,
            Self::Project(refusal) if refusal.field().is_some() => 422,
            Self::Canvas(refusal) if refusal.field().is_some() => 422,
            Self::Conflict(_)
            | Self::Board(_)
            | Self::Project(_)
            | Self::Canvas(_)
            | Self::Suspending(_)
            | Self::Stale { .. }
            | Self::Withheld(_)
            | Self::Full(_) => 409,
            Self::TooLarge(_) => 413,
            Self::StorageDown(_)
            | Self::ScannerDown(_)
            | Self::WorkspaceBusy
            | Self::WorkspaceUnavailable(_) => 503,
            Self::RateLimited { .. } | Self::TooManyStreams { .. } => 429,
            Self::Internal(_) => 500,
        }
    }

    /// The seconds after which it is worth trying again, if it says so.
    pub fn retry_after(&self) -> Option<u64> {
        match self {
            Self::RateLimited { retry_after } => Some(*retry_after),
            Self::WorkspaceBusy => Some(2),
            Self::WorkspaceUnavailable(_) => Some(30),
            _ => None,
        }
    }

    /// Turns a UNIQUE violation into a conflict with `message`; leaves other errors alone.
    pub fn on_duplicate(error: rusqlite::Error, message: impl Into<String>) -> Self {
        match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::ConstraintViolation) => Self::Conflict(message.into()),
            _ => error.into(),
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::internal(error)
    }
}
