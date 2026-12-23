use axum::extract::Query;
use axum::http::header;
use axum::response::IntoResponse;
use axum::{Router, routing::get};

use crate::ui::files::viewer as viewer_window;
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
    let headers = [(header::CACHE_CONTROL, "public, max-age=31536000, immutable")];
    (headers, viewer_window(lang))
}

/// Cached for good: pages link to assets with their version in the URL.
fn asset(content_type: &'static str, body: &'static str) -> impl IntoResponse {
    let headers = [
        (header::CONTENT_TYPE, content_type),
        (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
    ];
    (headers, body)
}
