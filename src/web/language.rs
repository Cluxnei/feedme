//! Which language a request is answered in, and the choice of another.

use std::convert::Infallible;

use axum::extract::{FromRequestParts, RawForm, State};
use axum::http::header;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Router, routing::post};
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::SameSite;
use serde::Deserialize;

use super::WebResult;
use super::login::{LOGIN_COOKIE, cookie, local_path};
use super::session::{self, parse_form};
use crate::{App, Error, Language};

const COOKIE: &str = "feedme_language";
/// What assets/live.js asks for its fragments in: the language of the page they go into, which may
/// be older than a choice made in another tab.
const PAGE_LANGUAGE: &str = "x-page-language";

pub fn router() -> Router<App> {
    // Under /login, the only place where the cookie behind the login form's token is sent.
    Router::new().route("/login/language", post(choose))
}

/// One that is offered. It may have been, when it was chosen.
fn chosen_from(code: &str) -> Option<Language> {
    let language: Language = code.parse().ok()?;
    language.is_offered().then_some(language)
}

/// The page's own, for a fragment; then the person's choice; then the browser's; then English.
impl<S: Sync> FromRequestParts<S> for Language {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        let text = |name| parts.headers.get(name)?.to_str().ok();
        let page = text(PAGE_LANGUAGE).and_then(chosen_from);
        let chosen = || {
            let jar = CookieJar::from_headers(&parts.headers);
            chosen_from(jar.get(COOKIE)?.value())
        };
        let accepted = || Language::accepted(text(header::ACCEPT_LANGUAGE.as_str())?);
        Ok(page
            .or_else(chosen)
            .or_else(accepted)
            .unwrap_or(Language::English))
    }
}

#[derive(Deserialize)]
struct Choice {
    language: Language,
    /// Where the person was.
    #[serde(default)]
    next: String,
}

/// From the login page or, once logged in, from any other: either cookie may be behind the token.
async fn choose(
    State(app): State<App>,
    jar: CookieJar,
    RawForm(body): RawForm,
) -> WebResult<Response> {
    let Choice { language, next } = [session::COOKIE, LOGIN_COOKIE]
        .iter()
        .filter_map(|name| jar.get(name))
        .map(|cookie| parse_form(&body, cookie.value()))
        .reduce(Result::or)
        .unwrap_or_else(|| Err(Error::Forbidden("no cookie for the CSRF token".into())))?;
    let mut chosen = cookie(&app, COOKIE, language.code().into(), "/", SameSite::Lax);
    chosen.set_max_age(time::Duration::days(365));
    Ok((jar.add(chosen), Redirect::to(local_path(&next))).into_response())
}
