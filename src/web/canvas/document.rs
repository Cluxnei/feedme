//! What a frame shows, as a document: the only answer of feedme that runs code which somebody wrote.
//!
//! It has no origin, so it reaches no session, no storage and no page, and no network either. What each header is for:
//!
//! - `sandbox` takes the origin away, whoever opens the document and however. The `<iframe>` has the same, `ui::canvas::SANDBOX`.
//! - The rest of the policy lets it use what is in it, and ask for nothing. Going to another address is a request too: the
//!   `frame-src` of our own page keeps it in here (`http.rs`).
//! - `Connection-Allowlist` is a wall around all of the network, for what no policy names: WebRTC, looking names up,
//!   connecting ahead. Browsers that do not know it have `assets/canvas/guard.js`.
//! - It is only for a frame of our pages. On a page of its own, under our address, it could pass for one of ours.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::version_url;
use crate::service::canvas::Kind;
use crate::service::canvas::versions::{self, Version};
use crate::web::{Cx, WebResult};
use crate::{App, Error};

const POLICY: &str = "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
                      img-src data: blob:; font-src data: blob:; media-src data: blob:; \
                      form-action 'none'; base-uri 'none'; frame-ancestors 'self'";

/// Every feature that a browser may ask about, for nobody.
const NO_FEATURES: &str = "accelerometer=(), ambient-light-sensor=(), attribution-reporting=(), autoplay=(), battery=(), \
     bluetooth=(), browsing-topics=(), camera=(), captured-surface-control=(), clipboard-read=(), clipboard-write=(), \
     compute-pressure=(), cross-origin-isolated=(), deferred-fetch=(), deferred-fetch-minimal=(), display-capture=(), \
     encrypted-media=(), focus-without-user-activation=(), fullscreen=(), gamepad=(), geolocation=(), gyroscope=(), hid=(), \
     identity-credentials-get=(), idle-detection=(), join-ad-interest-group=(), keyboard-map=(), language-detector=(), \
     language-model=(), local-fonts=(), local-network-access=(), magnetometer=(), microphone=(), midi=(), \
     on-device-speech-recognition=(), otp-credentials=(), payment=(), picture-in-picture=(), private-aggregation=(), \
     private-state-token-issuance=(), private-state-token-redemption=(), publickey-credentials-create=(), \
     publickey-credentials-get=(), rewriter=(), run-ad-auction=(), screen-wake-lock=(), serial=(), shared-storage=(), \
     shared-storage-select-url=(), speaker-selection=(), storage-access=(), summarizer=(), sync-xhr=(), translator=(), \
     unload=(), usb=(), web-share=(), window-management=(), writer=(), xr-spatial-tracking=()";

const GUARD: &str = include_str!("../../../assets/canvas/guard.js");
/// An SVG fills its frame, if it says what of it there is to show. It is read as part of a page: with a forgotten
/// namespace it would be no image by itself.
const AS_IMAGE: &str = "<style>html,body{height:100%;margin:0}body>svg{display:block}\
                        body>svg[viewBox]{width:100%;height:100%}</style>";

/// What a page of this session knows, for the browsers that do not say where a document goes: they are old, or feedme is
/// at plain http, over which none says it. An address that somebody was sent does not have theirs.
pub fn proof(csrf: &str, frame: &str, version: i64) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(format!("frame:{csrf}:{frame}:{version}")))
}

#[derive(Deserialize)]
pub struct Asked {
    #[serde(default)]
    proof: String,
}

pub async fn show(
    State(app): State<App>,
    cx: Cx,
    Path((_, frame, version)): Path<(String, String, String)>,
    Query(asked): Query<Asked>,
    headers: HeaderMap,
) -> WebResult<Response> {
    let number: i64 = version.parse().map_err(|_| Error::NotFound("version"))?;
    let (actor, slug, id) = (
        cx.session.actor.clone(),
        cx.slug().to_owned(),
        frame.clone(),
    );
    let version = app
        .call(move |app| versions::version(app, &actor, &slug, &id, number))
        .await?;
    let framed = match headers.get("sec-fetch-dest") {
        Some(place) => place == "iframe",
        None => asked.proof == proof(&cx.session.csrf, &frame, number),
    };
    let mut answer = if framed {
        // Another release may have another policy and guard.
        let tag = format!("\"{}-{number}\"", env!("CARGO_PKG_VERSION"));
        let known = headers.get(header::IF_NONE_MATCH);
        let mut answer = match known.is_some_and(|known| known.as_bytes() == tag.as_bytes()) {
            true => StatusCode::NOT_MODIFIED.into_response(),
            false => axum::response::Html(document(&version)).into_response(),
        };
        let tag = HeaderValue::from_str(&tag).map_err(Error::internal)?;
        answer.headers_mut().insert(header::ETAG, tag);
        guarded(answer.headers_mut());
        answer
    } else {
        Redirect::to(&version_url(cx.slug(), &frame, number)).into_response()
    };
    let vary = HeaderValue::from_static("sec-fetch-dest");
    answer.headers_mut().insert(header::VARY, vary);
    Ok(answer)
}

fn guarded(headers: &mut HeaderMap) {
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (HeaderName::from_static("permissions-policy"), NO_FEATURES),
        (HeaderName::from_static("connection-allowlist"), "()"),
        (HeaderName::from_static("x-dns-prefetch-control"), "off"),
        // The browser may keep it, but asks each time: access is checked, and may be gone.
        (header::CACHE_CONTROL, "private, no-cache"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
}

/// The guard comes first, before anything of the body can run.
fn document(version: &Version) -> String {
    let style = match version.kind {
        Kind::Html => "",
        Kind::Svg => AS_IMAGE,
    };
    let body = without_shadows(&version.body);
    format!("<!DOCTYPE html><meta charset=\"utf-8\"><script>{GUARD}</script>{style}{body}")
}

/// A shadow root that the markup itself makes can be closed to every script, and the guard has to see what is in one. The
/// name of an attribute has one spelling, but for its case.
fn without_shadows(body: &str) -> String {
    const MODE: &str = "shadowrootmode";
    // Bytes outside of ASCII stay as they are, so every place is the same in both.
    let lower = body.to_ascii_lowercase();
    let mut out = String::with_capacity(body.len());
    let mut done = 0;
    for (at, _) in lower.match_indices(MODE) {
        out.push_str(&body[done..at]);
        out.push_str("data-shadow");
        done = at + MODE.len();
    }
    out.push_str(&body[done..]);
    out
}

#[cfg(test)]
mod tests {
    use super::without_shadows;

    #[test]
    fn no_shadow_is_left_in_a_body() {
        let body = "é<template ShadowRootMode=closed>ü</template><template shadowrootmode='open'>";
        let left = "é<template data-shadow=closed>ü</template><template data-shadow='open'>";
        assert_eq!(without_shadows(body), left);
        assert_eq!(without_shadows("<p>nothing</p>"), "<p>nothing</p>");
    }
}
