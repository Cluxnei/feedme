use axum::Extension;
use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use maud::{Html, html};

use crate::service::attachments::Withheld;
use crate::service::suspensions::{Kind, Notice};
use crate::texts::say;
use crate::ui::brand::{State, symbol};
use crate::ui::files::withheld_words;
use crate::ui::layout::{Document, document};
use crate::ui::suspension::{Suspended, suspended};
use crate::{Error, Language};

pub type WebResult<T> = Result<T, WebError>;

pub enum WebError {
    /// Not logged in: go and do so, then come back to this path.
    Login(String),
    Error(Error),
}

impl From<Error> for WebError {
    fn from(error: Error) -> Self {
        match error {
            Error::Unauthenticated => Self::Login("/".into()),
            other => Self::Error(other),
        }
    }
}

impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        let error = match self {
            Self::Login(next) if next == "/" => return Redirect::to("/login").into_response(),
            Self::Login(next) => {
                let query = serde_urlencoded::to_string([("next", next)]).unwrap_or_default();
                return Redirect::to(&format!("/login?{query}")).into_response();
            }
            Self::Error(error) => error,
        };
        if let Error::Internal(cause) = &error {
            tracing::error!("{cause:#}");
        }
        let status = StatusCode::from_u16(error.status()).expect("a valid status");
        let retry_after = error.retry_after();
        let failure = match error {
            Error::Suspended(notice) => Failure::Suspended(notice),
            Error::Withheld(why) => Failure::Withheld(why),
            Error::WorkspaceBusy | Error::WorkspaceUnavailable(_) => Failure::Workspace,
            _ => Failure::Other,
        };
        let mut response = (status, Extension(failure)).into_response();
        if let Some(seconds) = retry_after {
            let headers = response.headers_mut();
            headers.insert(header::RETRY_AFTER, seconds.into());
        }
        response
    }
}

/// Marks an answer that `pages` has yet to give a body, where its status does not say it all.
#[derive(Clone)]
enum Failure {
    Suspended(Box<Notice>),
    /// Why a file cannot be had.
    Withheld(Withheld),
    /// This workspace is busy or does not open, and the others do.
    Workspace,
    Other,
}

/// Writes the error pages: only here is the reader's language known. The refusals of axum itself,
/// such as a query that does not parse, come as plain text or as nothing, and get a page too.
pub async fn pages(lang: Language, request: Request, next: Next) -> Response {
    let (mut parts, body) = next.run(request).await.into_parts();
    let bare = match parts.headers.get(header::CONTENT_TYPE) {
        Some(kind) => kind.as_bytes().starts_with(b"text/plain"),
        None => true,
    };
    let refused = parts.status.is_client_error() && bare;
    let failure = parts.extensions.remove::<Failure>();
    if failure.is_none() && !refused {
        return Response::from_parts(parts, body);
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::CONTENT_TYPE);
    let page = match failure {
        Some(Failure::Suspended(notice)) => suspended_page(lang, &notice),
        Some(Failure::Withheld(why)) => withheld_page(lang, why),
        Some(Failure::Workspace) => workspace_page(lang),
        _ => page(lang, parts.status),
    };
    (parts, page).into_response()
}

fn suspended_page(lang: Language, notice: &Notice) -> Html {
    let shown = Suspended {
        workspace: notice.subject == Kind::Workspace,
        ban: notice.ban,
        reason: notice.reason.as_deref().unwrap_or_default(),
        until: notice.until,
        reference: &notice.reference,
        contact: notice.contact.as_deref(),
    };
    document(
        Document::new(lang, say!(lang, error::suspended)),
        html! { main.single { (suspended(lang, &shown)) } },
    )
}

fn workspace_page(lang: Language) -> Html {
    let title = say!(lang, error::workspace_not_available);
    let text = say!(lang, error::what_is_in_it_is_not_lost);
    message_page(lang, title, text)
}

fn withheld_page(lang: Language, why: Withheld) -> Html {
    let (_, text) = withheld_words(lang, why);
    message_page(lang, say!(lang, files::not_available), text)
}

fn page(lang: Language, status: StatusCode) -> Html {
    let (title, text) = match status {
        StatusCode::NOT_FOUND => (
            say!(lang, error::page_not_found),
            say!(lang, error::does_not_exist_or_you),
        ),
        StatusCode::FORBIDDEN => (
            say!(lang, error::not_allowed),
            say!(lang, error::you_do_not_have_permission),
        ),
        StatusCode::PAYLOAD_TOO_LARGE => (
            say!(lang, error::too_large),
            say!(lang, error::comment_was_not_posted_go),
        ),
        // Of what people can do here, only an image can find no room.
        StatusCode::CONFLICT => (
            say!(lang, error::no_room_for_more_files),
            say!(lang, error::comment_was_not_posted_card),
        ),
        StatusCode::UNPROCESSABLE_ENTITY => (
            say!(lang, error::not_accepted),
            say!(lang, error::comment_takes_text_and_up),
        ),
        StatusCode::SERVICE_UNAVAILABLE => (
            say!(lang, error::files_not_available_now),
            say!(lang, error::everything_else_works_comment_with),
        ),
        StatusCode::TOO_MANY_REQUESTS => (
            say!(lang, error::too_many_requests),
            say!(lang, error::your_account_asking_for_far),
        ),
        StatusCode::INTERNAL_SERVER_ERROR => (
            say!(lang, error::internal_error),
            say!(lang, error::error_was_logged_try_again),
        ),
        _ => (
            say!(lang, error::invalid_request),
            say!(lang, error::check_address_or_go_back),
        ),
    };
    message_page(lang, title, text)
}

fn message_page(lang: Language, title: &str, text: &str) -> Html {
    document(
        Document::new(lang, title),
        html! {
           main.single { div.sheet.alone.nothing {
               (symbol(State::Idle))
               h1 { (title) }
               p { (text) }
               a.button href="/" { (say!(lang, error::go_to_start_page)) }
           } }
        },
    )
}
