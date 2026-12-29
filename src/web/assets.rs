use axum::extract::Query;
use axum::http::{HeaderName, header};
use axum::response::IntoResponse;
use axum::{Router, routing::get};
use maud::{DOCTYPE, html};

use crate::ui::files::viewer as viewer_window;
use crate::ui::layout::VERSION;
use crate::{App, Language};

pub fn router() -> Router<App> {
    let css = include_str!(concat!(env!("OUT_DIR"), "/app.css"));
    let rich = include_str!("../../assets/rich.css");
    let js = include_str!("../../assets/live.js");
    let favicon = include_str!("../../assets/brand/favicon.svg");
    Router::new()
        .route("/assets/app.css", get(async || asset("text/css", css)))
        .route("/assets/rich.css", get(async || asset("text/css", rich)))
        .route(
            "/assets/live.js",
            get(async || asset("text/javascript", js)),
        )
        .route(
            "/assets/view.js",
            get(async || asset("text/javascript", include_str!("../../assets/view.js"))),
        )
        .route(
            "/assets/view.css",
            get(async || asset("text/css", include_str!("../../assets/view.css"))),
        )
        .route("/assets/viewer.html", get(viewer))
        .route(
            "/assets/images.js",
            get(async || asset("text/javascript", include_str!("../../assets/images.js"))),
        )
        .route(
            "/assets/canvas.js",
            get(async || {
                asset(
                    "text/javascript",
                    include_str!("../../assets/canvas/canvas.js"),
                )
            }),
        )
        .route(
            "/assets/canvas.css",
            get(async || asset("text/css", include_str!("../../assets/canvas/canvas.css"))),
        )
        .route(
            "/assets/draw.js",
            get(async || {
                asset(
                    "text/javascript",
                    include_str!("../../assets/diagram/draw.js"),
                )
            }),
        )
        .route(
            "/assets/diagram.html",
            get(async || framed(&["mermaid.js", "frame.js"])),
        )
        .route(
            "/assets/picture.html",
            get(async || framed(&["picture.js"])),
        )
        .route(
            "/assets/frame.js",
            get(async || for_frames(include_str!("../../assets/diagram/frame.js"))),
        )
        .route(
            "/assets/picture.js",
            get(async || for_frames(include_str!("../../assets/diagram/picture.js"))),
        )
        .route(
            "/assets/mermaid.js",
            get(async || {
                // As it is in the binary: every browser takes it.
                let packed: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mermaid.js.gz"));
                ([(header::CONTENT_ENCODING, "gzip")], for_frames(packed))
            }),
        )
        .route(
            "/assets/font.woff2",
            get(async || packed("font/woff2", include_bytes!("../../assets/font.woff2"))),
        )
        .route(
            "/assets/favicon.svg",
            get(async || {
                // It has a style of its own, to follow the system's theme.
                let policy = "default-src 'none'; style-src 'unsafe-inline'";
                let headers = [(header::CONTENT_SECURITY_POLICY, policy)];
                (headers, asset("image/svg+xml", favicon))
            }),
        )
}

#[derive(serde::Deserialize)]
struct Words {
    #[serde(default)]
    lang: String,
}

/// The window that view.js opens, in the language of the page that it is for.
async fn viewer(Query(Words { lang }): Query<Words>) -> impl IntoResponse {
    let lang = lang.parse().unwrap_or(Language::English);
    let headers = [(header::CACHE_CONTROL, FOREVER)];
    (headers, viewer_window(lang))
}

/// A document for a frame of assets/diagram/draw.js, which handles what agents wrote. It has no origin, whoever
/// opens it, and may run these scripts and nothing else: no request, no image, no link out.
fn framed(scripts: &[&str]) -> impl IntoResponse + use<> {
    let policy = "sandbox allow-scripts; default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; \
                  base-uri 'none'; form-action 'none'; frame-ancestors 'self'";
    let headers = [
        (header::CONTENT_SECURITY_POLICY, policy),
        (header::CACHE_CONTROL, FOREVER),
    ];
    let document = html! {
        (DOCTYPE)
        html {
            head { meta charset="utf-8"; }
            body {
                @for script in scripts { script src={ "/assets/" (script) "?v=" (VERSION) } {} }
            }
        }
    };
    (headers, document)
}

/// A script for a frame without an origin, to which everything is from elsewhere, this server too.
fn for_frames<T: IntoResponse>(script: T) -> impl IntoResponse {
    let headers = [
        (header::CONTENT_TYPE, "text/javascript"),
        (header::CACHE_CONTROL, FOREVER),
        (
            HeaderName::from_static("cross-origin-resource-policy"),
            "cross-origin",
        ),
    ];
    (headers, script)
}

const FOREVER: &str = "public, max-age=31536000, immutable";

/// Cached for good: pages link to assets with their version in the URL.
fn asset(content_type: &'static str, body: &'static str) -> impl IntoResponse {
    packed(content_type, body.as_bytes())
}

/// The same, for what is no text.
fn packed(content_type: &'static str, body: &'static [u8]) -> impl IntoResponse {
    let headers = [
        (header::CONTENT_TYPE, content_type),
        (header::CACHE_CONTROL, FOREVER),
    ];
    (headers, body)
}
