use axum::Extension;
use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use maud::{Html, html};

use crate::service::attachments::Withheld;
use crate::service::suspensions::{Kind, Notice};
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
        let retry_after = match error {
            Error::RateLimited { retry_after } => Some(retry_after),
            _ => None,
        };
        let withheld = match &error {
            Error::Withheld(why) => Some(*why),
            _ => None,
        };
        let notice = match error {
            Error::Suspended(notice) => Some(notice),
            _ => None,
        };
        let mut response = (status, Extension(Failure(notice, withheld))).into_response();
        if let Some(seconds) = retry_after {
            let headers = response.headers_mut();
            headers.insert(header::RETRY_AFTER, seconds.into());
        }
        response
    }
}

/// Marks an answer that `pages` has yet to give a body. With the notice for who is suspended, or why a file
/// cannot be had.
#[derive(Clone)]
struct Failure(Option<Box<Notice>>, Option<Withheld>);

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
        Some(Failure(Some(notice), _)) => suspended_page(lang, &notice),
        Some(Failure(None, Some(why))) => withheld_page(lang, why),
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
        Document::new(lang, lang.pick("Suspended", "Suspensão")),
        html! { main.single { (suspended(lang, &shown)) } },
    )
}

fn withheld_page(lang: Language, why: Withheld) -> Html {
    let (_, text) = withheld_words(lang, why);
    say(lang, lang.pick("Not available", "Não disponível"), text)
}

fn page(lang: Language, status: StatusCode) -> Html {
    let (title, text) = match status {
        StatusCode::NOT_FOUND => (
            lang.pick("Page not found", "Página não encontrada"),
            lang.pick(
                "It does not exist, or you do not have access to it.",
                "Ela não existe, ou você não tem acesso a ela.",
            ),
        ),
        StatusCode::FORBIDDEN => (
            lang.pick("Not allowed", "Sem permissão"),
            lang.pick(
                "You do not have permission to do this. If you sent a form, reload the page and try again.",
                "Você não tem permissão para isso. Se enviou um formulário, recarregue a página e tente de novo.",
            ),
        ),
        StatusCode::PAYLOAD_TOO_LARGE => (
            lang.pick("Too large", "Grande demais"),
            lang.pick(
                "The comment was not posted. Go back, and choose smaller images or fewer of them.",
                "O comentário não foi publicado. Volte e escolha imagens menores, ou menos imagens.",
            ),
        ),
        // Of what people can do here, only an image can find no room.
        StatusCode::CONFLICT => (
            lang.pick("No room for more files", "Não cabem mais arquivos"),
            lang.pick(
                "The comment was not posted: the card or the workspace has all the files it can. Go back, and post it without images.",
                "O comentário não foi publicado: o card ou o workspace já tem todos os arquivos que pode. Volte e publique sem imagens.",
            ),
        ),
        StatusCode::UNPROCESSABLE_ENTITY => (
            lang.pick("Not accepted", "Não foi aceito"),
            lang.pick(
                "A comment takes text, and up to 10 PNG, JPEG, WebP or GIF images. Go back and check them.",
                "Um comentário aceita texto e até 10 imagens PNG, JPEG, WebP ou GIF. Volte e confira.",
            ),
        ),
        StatusCode::SERVICE_UNAVAILABLE => (
            lang.pick("Files are not available now", "Os arquivos estão fora do ar"),
            lang.pick(
                "Everything else works. A comment with images was not posted: go back and try again in a while, or post it without them.",
                "O resto funciona. Um comentário com imagens não foi publicado: volte e tente de novo daqui a pouco, ou publique sem elas.",
            ),
        ),
        StatusCode::TOO_MANY_REQUESTS => (
            lang.pick("Too many requests", "Pedidos demais"),
            lang.pick(
                "Your account is asking for far more than usual. Wait a minute and reload the page.",
                "Sua conta está fazendo muito mais pedidos do que o normal. Espere um minuto e recarregue a página.",
            ),
        ),
        StatusCode::INTERNAL_SERVER_ERROR => (
            lang.pick("Internal error", "Algo deu errado"),
            lang.pick(
                "The error was logged. Try again.",
                "O erro foi registrado. Tente de novo.",
            ),
        ),
        _ => (
            lang.pick("Invalid request", "Pedido inválido"),
            lang.pick(
                "Check the address, or go back and try again.",
                "Confira o endereço ou volte e tente de novo.",
            ),
        ),
    };
    say(lang, title, text)
}

fn say(lang: Language, title: &str, text: &str) -> Html {
    let text = html! {
        (text) " " a href="/" { (lang.pick("Go to the start page", "Ir para o início")) }
    };
    document(
        Document::new(lang, title),
        html! { main.single { div.empty { h1 { (title) } p { (text) } } } },
    )
}
