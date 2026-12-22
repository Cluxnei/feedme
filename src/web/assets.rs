use axum::http::header;
use axum::response::IntoResponse;
use axum::{Router, routing::get};

use crate::App;

pub fn router() -> Router<App> {
    let css = include_str!(concat!(env!("OUT_DIR"), "/app.css"));
    let js = include_str!("../../assets/live.js");
    let icon = include_str!("../../assets/icon.svg");
    Router::new()
        .route("/assets/app.css", get(async || asset("text/css", css)))
        .route(
            "/assets/live.js",
            get(async || asset("text/javascript", js)),
        )
        .route(
            "/assets/icon.svg",
            get(async || asset("image/svg+xml", icon)),
        )
}

/// Cached for good: pages link to assets with their version in the URL.
fn asset(content_type: &'static str, body: &'static str) -> impl IntoResponse {
    let headers = [
        (header::CONTENT_TYPE, content_type),
        (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
    ];
    (headers, body)
}
