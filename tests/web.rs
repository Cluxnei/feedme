mod common;

use axum::body::Body;
use axum::http::{Request, Response, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::service::{Role, agents, workspaces};

/// A browser, as far as cookies and forms go.
struct Browser<'w> {
    world: &'w World,
    cookies: Vec<(String, String)>,
}

impl<'w> Browser<'w> {
    fn new(world: &'w World) -> Self {
        let cookies = Vec::new();
        Self { world, cookies }
    }

    async fn request(&mut self, method: &str, path: &str, form: &[(&str, &str)]) -> Response<Body> {
        let cookies: Vec<String> = self
            .cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::COOKIE, cookies.join("; "))
            .header(header::ACCEPT_LANGUAGE, "pt-BR")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(serde_urlencoded::to_string(form).unwrap()))
            .unwrap();
        let response = self.world.send(request).await;
        for cookie in response.headers().get_all(header::SET_COOKIE) {
            let cookie = cookie.to_str().unwrap();
            assert!(
                cookie.contains("HttpOnly") || cookie.contains("Max-Age=0"),
                "{cookie}"
            );
            let (name, value) = cookie.split(';').next().unwrap().split_once('=').unwrap();
            self.cookies.retain(|(known, _)| known != name);
            if !value.is_empty() {
                self.cookies.push((name.into(), value.into()));
            }
        }
        response
    }

    async fn get(&mut self, path: &str) -> (StatusCode, String) {
        let response = self.request("GET", path, &[]).await;
        (response.status(), text(response).await)
    }

    fn forget_session(&mut self) {
        self.cookies.retain(|(name, _)| name != "feedme_session");
    }

    async fn log_in(&mut self, username: &str, password: &str, next: &str) -> Response<Body> {
        let (_, page) = self.get("/login").await;
        let csrf = csrf(&page);
        let form = [
            ("csrf", csrf.as_str()),
            ("username", username),
            ("password", password),
            ("next", next),
        ];
        self.request("POST", "/login", &form).await
    }
}

fn csrf(page: &str) -> String {
    let (_, rest) = page
        .split_once("name=\"csrf\" value=\"")
        .expect("a CSRF field");
    rest.split_once('"').unwrap().0.to_owned()
}

fn location(response: &Response<Body>) -> &str {
    response.headers()[header::LOCATION].to_str().unwrap()
}

#[tokio::test]
async fn logs_in_and_out() {
    let w = World::new();
    let mut browser = Browser::new(&w);
    let asked = browser.request("GET", "/w/casa/search?q=a", &[]).await;
    assert_eq!(location(&asked), "/login?next=%2Fw%2Fcasa%2Fsearch%3Fq%3Da");

    let wrong = browser.log_in("ana", "wrong", "/").await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    let entered = browser.log_in("Ana", PASSWORD, "/w/casa/search?q=a").await;
    assert_eq!(entered.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&entered), "/w/casa/search?q=a");
    let set = entered.headers().get_all(header::SET_COOKIE);
    let set: Vec<&str> = set.iter().map(|cookie| cookie.to_str().unwrap()).collect();
    let [cookie, device] = set[..] else {
        panic!("{set:?}")
    };
    assert!(cookie.starts_with("feedme_session=") && device.starts_with("feedme_device="));
    assert!(
        cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"),
        "{cookie}"
    );
    assert!(cookie.contains("Max-Age=2592000"), "{cookie}");

    let (status, page) = browser.get("/w/casa/board").await;
    assert_eq!(status, StatusCode::OK);
    let kept = browser.cookies.clone();
    let out = browser
        .request("POST", "/logout", &[("csrf", &csrf(&page))])
        .await;
    assert_eq!(location(&out), "/login");
    // The session is gone, not only its cookie.
    browser.cookies = kept;
    assert_eq!(browser.get("/w/casa/board").await.0, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn forms_need_their_token() {
    let w = World::new();
    let mut browser = Browser::new(&w);
    let login = [("csrf", "x"), ("username", "ana"), ("password", PASSWORD)];
    // Without a cookie, then with one that the token is not from.
    for _ in 0..2 {
        let refused = browser.request("POST", "/login", &login).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    }
    browser.log_in("ana", PASSWORD, "/").await;
    let refused = browser.request("POST", "/logout", &[("csrf", "x")]).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(browser.get("/w/casa/board").await.0, StatusCode::OK);
}

#[tokio::test]
async fn cross_site_posts_are_refused() {
    let w = World::new();
    let request = Request::post("/login").header("sec-fetch-site", "cross-site");
    let response = w.send(request.body(Body::empty()).unwrap()).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn guessing_is_throttled() {
    let w = World::new();
    let mut browser = Browser::new(&w);
    for _ in 0..5 {
        let wrong = browser.log_in("ana", "wrong", "/").await;
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    }
    // Even the right password, now.
    let refused = browser.log_in("ana", PASSWORD, "/").await;
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(refused.headers().contains_key(header::RETRY_AFTER));
    assert_eq!(
        browser.log_in("rui", PASSWORD, "/").await.status(),
        StatusCode::SEE_OTHER
    );
}

#[tokio::test]
async fn failed_logins_elsewhere_do_not_reach_a_browser_that_was_here_before() {
    let w = World::new();
    let mut known = Browser::new(&w);
    known.log_in("ana", PASSWORD, "/").await;
    let mut stranger = Browser::new(&w);
    for _ in 0..5 {
        stranger.log_in("ana", "wrong", "/").await;
    }
    // From the same address, both of them.
    let refused = stranger.log_in("ana", PASSWORD, "/").await;
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    known.forget_session();
    let entered = known.log_in("ana", PASSWORD, "/").await;
    assert_eq!(entered.status(), StatusCode::SEE_OTHER);

    // Being known to one account says nothing to another, and the browser has a limit of its own.
    let device = known
        .cookies
        .iter()
        .find(|(name, _)| name == "feedme_device");
    let device = device.unwrap().clone();
    for _ in 0..5 {
        known.forget_session();
        known.log_in("ana", "wrong", "/").await;
    }
    known.forget_session();
    let refused = known.log_in("ana", PASSWORD, "/").await;
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    stranger.cookies.push(device);
    for _ in 0..5 {
        stranger.log_in("rui", "wrong", "/").await;
    }
    let refused = stranger.log_in("rui", PASSWORD, "/").await;
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn pages_show_only_ones_own_workspaces() {
    let w = World::new();
    w.agent("casa", "codex", Role::Member);
    w.agent("loja", "hidden-agent", Role::Member);
    agents::set_role(&w.app, &w.root, "casa", "codex", Role::Viewer).unwrap();
    workspaces::rename(&w.app, &w.root, "casa", "<b>Casa</b>").unwrap();
    let mut browser = Browser::new(&w);
    browser.log_in("ana", PASSWORD, "/").await;

    let (_, picker) = browser.get("/workspaces").await;
    assert!(picker.contains("/w/casa/board") && !picker.contains("loja"));
    for path in [
        "board",
        "wiki",
        "activity",
        "activity/feed",
        "search",
        "events",
    ] {
        let (status, _) = browser.get(&format!("/w/loja/{path}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }

    let (_, activity) = browser.get("/w/casa/activity").await;
    assert!(activity.contains("criou o agente <em><a class=\"who\""));
    assert!(activity.contains(">codex</a></em> como membro"));
    assert!(activity.contains(">codex</a></em> de membro para leitor"));
    assert!(activity.contains("&lt;b&gt;Casa") && !activity.contains("<b>Casa"));
    assert!(activity.contains("data-live=\"/w/casa/activity/feed\""));
    // The live region swaps in exactly what the page rendered.
    let (_, feed) = browser.get("/w/casa/activity/feed").await;
    assert!(feed.starts_with("<ol") && activity.contains(&feed));

    let (_, found) = browser.get("/w/casa/search?q=cod").await;
    assert!(found.contains("codex"));
    let (_, nothing) = browser.get("/w/casa/search?q=hidden").await;
    assert!(nothing.contains("Nada encontrado"));
}

#[tokio::test]
async fn design_and_assets_need_no_login() {
    let w = World::new();
    let mut browser = Browser::new(&w);
    for path in [
        "/design",
        "/design?theme=dark",
        "/assets/app.css",
        "/assets/live.js",
        "/assets/favicon.svg",
        "/healthz",
    ] {
        let response = browser.request("GET", path, &[]).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert!(
            response
                .headers()
                .contains_key(header::CONTENT_SECURITY_POLICY)
        );
    }
    assert_eq!(browser.get("/nothing").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn nothing_is_for_search_engines() {
    let w = World::new();
    let mut browser = Browser::new(&w);
    // The login page, where strangers and crawlers end up, a redirect to it, and what is not there.
    for path in ["/login", "/", "/design", "/assets/app.css", "/nothing"] {
        let response = browser.request("GET", path, &[]).await;
        assert_eq!(response.headers()["x-robots-tag"], "noindex", "{path}");
    }
}
