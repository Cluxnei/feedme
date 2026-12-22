//! The response headers that keep each page to its own origin, and HTTPS pinning over https only.

mod common;

use axum::body::Body;
use axum::http::{Request, header};
use common::World;
use feedme::{App, Config, http};
use tower::ServiceExt;

async fn headers_of(router: axum::Router, uri: &str) -> axum::http::HeaderMap {
    let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
    router.oneshot(request).await.unwrap().headers().clone()
}

#[tokio::test]
async fn responses_carry_the_isolating_headers() {
    let w = World::new();
    let h = headers_of(w.router(), "/healthz").await;
    assert!(
        h[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(h["cross-origin-opener-policy"], "same-origin");
    assert_eq!(h["cross-origin-resource-policy"], "same-origin");
    assert!(h.contains_key("permissions-policy"));
    // Over plain http, as a self-host may run, nothing is promised about https.
    assert!(!h.contains_key(header::STRICT_TRANSPORT_SECURITY));
}

#[tokio::test]
async fn https_is_pinned_only_when_served_over_https() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::open(Config {
        secure_cookies: true,
        ..Config::new(dir.path().join("t.db"))
    })
    .unwrap();
    let h = headers_of(http::router(app), "/healthz").await;
    // This host only, not subdomains: a self-host may share its domain with non-https sites.
    assert_eq!(h[header::STRICT_TRANSPORT_SECURITY], "max-age=63072000");
}
