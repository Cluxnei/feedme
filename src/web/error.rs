use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use maud::html;

use crate::Error;
use crate::ui::empty_state;
use crate::ui::layout::{Document, document};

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
        let (title, text) = match &error {
            Error::NotFound(_) => (
                "Página não encontrada",
                "Ela não existe, ou você não tem acesso a ela.",
            ),
            Error::Forbidden(_) => (
                "Sem permissão",
                "Você não tem permissão para isso. Se enviou um formulário, recarregue a página e tente de novo.",
            ),
            Error::Internal(_) => ("Algo deu errado", "O erro foi registrado. Tente de novo."),
            _ => (
                "Pedido inválido",
                "Confira o endereço ou volte e tente de novo.",
            ),
        };
        let page = document(
            Document {
                title,
                ..Document::default()
            },
            html! {
                main.single { (empty_state(title, html! { (text) " " a href="/" { "Ir para o início" } })) }
            },
        );
        let status = StatusCode::from_u16(error.status()).expect("a valid status");
        (status, page).into_response()
    }
}
