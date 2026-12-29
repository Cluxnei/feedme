//! The pages of canvases, and the one address that answers with what somebody wrote as a page that runs.

mod common;

use axum::body::Body;
use axum::http::{Request, Response, StatusCode, header};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use common::{PASSWORD, World, text};
use feedme::service::auth;
use feedme::service::board::cards::{self, NewCard};
use feedme::service::board::frames as links;
use feedme::service::canvas::frames::{self, Frame, FramePatch, NewFrame};
use feedme::service::canvas::versions::{self, Publish};
use feedme::service::canvas::{self, Canvas, CanvasPatch, Kind, NewCanvas};
use feedme::service::projects::{self, NewProject};
use sha2::{Digest, Sha256};

struct Site {
    w: World,
    canvas: Canvas,
    frame: Frame,
}

/// What a frame of these tests shows.
const BODY: &str = "<h1>zz</h1><script>run()</script>";

impl Site {
    fn new() -> Self {
        let w = World::new();
        let new = NewCanvas {
            name: "Screens".into(),
            ..NewCanvas::default()
        };
        let canvas = canvas::create(&w.app, &w.ana, "casa", new).unwrap();
        let new = NewFrame {
            title: "Login".into(),
            body: BODY.into(),
            summary: Some("the first draft".into()),
            ..NewFrame::default()
        };
        let frame = frames::create(&w.app, &w.ana, "casa", &canvas.id, new).unwrap();
        Self { w, canvas, frame }
    }

    fn session(&self, username: &str) -> String {
        let secret = auth::log_in(&self.w.app, username, PASSWORD, "test").unwrap();
        format!("feedme_session={secret}")
    }

    async fn get(&self, path: &str, headers: &[(&str, &str)]) -> Response<Body> {
        let mut request = Request::get(format!("/w/casa/{path}"));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        self.w.send(request.body(Body::empty()).unwrap()).await
    }

    async fn page(&self, cookie: &str, path: &str) -> String {
        let answer = self.get(path, &[("cookie", cookie)]).await;
        assert_eq!(answer.status(), StatusCode::OK, "{path}");
        text(answer).await
    }

    /// The address of the document that the frame's page shows to this session.
    async fn document(&self, cookie: &str) -> String {
        let page = self
            .page(cookie, &format!("frames/{}", self.frame.id))
            .await;
        let (_, rest) = page.split_once("<iframe src=\"/w/casa/").unwrap();
        rest.split_once('"').unwrap().0.to_owned()
    }

    async fn place(&self, cookie: &str, csrf: &str, x: i64, width: i64) -> (StatusCode, String) {
        let form = format!("csrf={csrf}&x={x}&y=20&width={width}&height=300");
        let request = Request::post(format!("/w/casa/frames/{}/place", self.frame.id))
            .header("cookie", cookie)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form));
        let answer = self.w.send(request.unwrap()).await;
        (answer.status(), text(answer).await)
    }

    fn area(&self) -> (i64, i64) {
        let now = frames::get(&self.w.app, &self.w.ana, "casa", &self.frame.id, false).unwrap();
        (now.frame.area.x, now.frame.area.width)
    }
}

fn header_of<'a>(answer: &'a Response<Body>, name: &str) -> &'a str {
    let value = answer.headers().get(name).expect(name);
    value.to_str().unwrap()
}

fn csrf(page: &str) -> String {
    let (_, rest) = page.split_once("name=\"csrf\" value=\"").unwrap();
    rest.split_once('"').unwrap().0.to_owned()
}

#[tokio::test]
async fn a_document_reaches_nothing_and_shows_only_in_a_frame() {
    let site = Site::new();
    let ana = site.session("ana");
    let address = site.document(&ana).await;
    let bare = address.split('?').next().unwrap();
    let framed = [("cookie", ana.as_str()), ("sec-fetch-dest", "iframe")];
    let answer = site.get(bare, &framed).await;
    assert_eq!(answer.status(), StatusCode::OK);
    let policy = header_of(&answer, "content-security-policy");
    let policy: Vec<&str> = policy.split("; ").map(str::trim).collect();
    assert_eq!(
        policy,
        [
            "sandbox allow-scripts",
            "default-src 'none'",
            "script-src 'unsafe-inline'",
            "style-src 'unsafe-inline'",
            "img-src data: blob:",
            "font-src data: blob:",
            "media-src data: blob:",
            "form-action 'none'",
            "base-uri 'none'",
            "frame-ancestors 'self'",
        ]
    );
    for (name, value) in [
        ("content-type", "text/html; charset=utf-8"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("connection-allowlist", "()"),
        ("cache-control", "private, no-cache"),
        ("vary", "sec-fetch-dest"),
    ] {
        assert_eq!(header_of(&answer, name), value, "{name}");
    }
    let features = header_of(&answer, "permissions-policy");
    assert!(
        features
            .split(", ")
            .all(|feature| feature.trim().ends_with("=()"))
    );
    let tag = header_of(&answer, "etag").to_owned();
    let body = text(answer).await;
    // What closes the rest runs before anything of the body.
    let guard = body.find("RTCPeerConnection").unwrap();
    assert!(guard < body.find(BODY).unwrap() && body.ends_with(BODY));
    let again = [framed[0], framed[1], ("if-none-match", tag.as_str())];
    let answer = site.get(bare, &again).await;
    assert_eq!(answer.status(), StatusCode::NOT_MODIFIED);
    assert!(header_of(&answer, "content-security-policy").starts_with("sandbox allow-scripts;"));

    // The page around it says the same of the frame, and may show nothing from elsewhere.
    let page = site
        .get(&format!("frames/{}", site.frame.id), &framed[..1])
        .await;
    assert!(header_of(&page, "content-security-policy").contains("frame-src 'self';"));
    assert!(
        text(page)
            .await
            .contains("title=\"Login\" sandbox=\"allow-scripts\"")
    );

    // Opened by itself, or in anything else, it is the page of that version, with nothing of the body.
    let version = format!("/w/casa/frames/{}/versions/1", site.frame.id);
    let rui = site.session("rui");
    for (path, headers) in [
        (address.as_str(), vec![("sec-fetch-dest", "document")]),
        (address.as_str(), vec![("sec-fetch-dest", "embed")]),
        (address.as_str(), vec![("sec-fetch-dest", "empty")]),
        // A browser that does not say, with an address that is not of a page of this session.
        (bare, vec![]),
        (&format!("{bare}?proof="), vec![]),
        (&site.document(&rui).await, vec![]),
    ] {
        let mut all = vec![framed[0]];
        all.extend(headers);
        let answer = site.get(path, &all).await;
        assert_eq!(answer.status(), StatusCode::SEE_OTHER, "{all:?}");
        assert_eq!(header_of(&answer, "location"), version);
        assert!(text(answer).await.is_empty());
    }
    let answer = site.get(&address, &framed[..1]).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert!(text(answer).await.ends_with(BODY));
}

#[tokio::test]
async fn a_document_is_only_for_who_may_see_its_workspace() {
    let site = Site::new();
    let address = site.document(&site.session("ana")).await;
    let framed = ("sec-fetch-dest", "iframe");
    let stranger = site.session("outsider");
    let answer = site.get(&address, &[framed, ("cookie", &stranger)]).await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    assert!(!text(answer).await.contains("run()"));
    let answer = site.get(&address, &[framed]).await;
    assert!(header_of(&answer, "location").starts_with("/login"));
    let viewer = site.session("rui");
    let answer = site.get(&address, &[framed, ("cookie", &viewer)]).await;
    assert_eq!(answer.status(), StatusCode::OK);
    for version in ["2", "0", "x"] {
        let path = format!("frames/{}/versions/{version}/document", site.frame.id);
        let answer = site.get(&path, &[framed, ("cookie", &viewer)]).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{version}");
    }
}

#[tokio::test]
async fn an_svg_fills_its_frame() {
    let site = Site::new();
    let new = NewFrame {
        title: "Logo".into(),
        kind: Kind::Svg,
        body: "<svg viewBox=\"0 0 1 1\"/>".into(),
        ..NewFrame::default()
    };
    let w = &site.w;
    let svg = frames::create(&w.app, &w.ana, "casa", &site.canvas.id, new).unwrap();
    let ana = site.session("ana");
    let path = format!("frames/{}/versions/1/document", svg.id);
    let framed = [("cookie", ana.as_str()), ("sec-fetch-dest", "iframe")];
    let answer = text(site.get(&path, &framed).await).await;
    assert!(
        answer.contains("body>svg[viewBox]{") && answer.ends_with("<svg viewBox=\"0 0 1 1\"/>")
    );
}

#[tokio::test]
async fn members_move_frames_and_a_refusal_says_why() {
    let site = Site::new();
    let w = &site.w;
    let ana = site.session("ana");
    let canvas = format!("canvases/{}", site.canvas.slug);
    let page = site.page(&ana, &canvas).await;
    let token = csrf(&page);
    assert!(page.contains("data-act=\"move\"") && page.contains("data-act=\"size\""));
    assert_eq!(
        site.place(&ana, &token, 10, 400).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(site.area(), (10, 400));
    assert_eq!(
        site.place(&ana, "x", 90, 400).await.0,
        StatusCode::FORBIDDEN
    );
    let (status, why) = site.place(&ana, &token, 90, 3).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        why,
        "\"A frame cannot be there, or of that size. It is back where it was.\""
    );

    let rui = site.session("rui");
    let page = site.page(&rui, &canvas).await;
    assert!(!page.contains("data-act=\"move\"") && !page.contains("data-act=\"size\""));
    assert!(page.contains("data-act=\"use\""));
    let (status, why) = site.place(&rui, &csrf(&page), 90, 400).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        why,
        "\"Only members move frames. It is back where it was.\""
    );
    let stranger = site.session("outsider");
    // Of the cookie, as the server makes it.
    let secret = stranger.strip_prefix("feedme_session=").unwrap();
    let token_there = URL_SAFE_NO_PAD.encode(Sha256::digest(format!("csrf:{secret}")));
    assert_eq!(
        site.place(&stranger, &token_there, 90, 400).await.0,
        StatusCode::NOT_FOUND
    );

    let away = CanvasPatch {
        archived: Some(true),
        ..CanvasPatch::default()
    };
    canvas::update(&w.app, &w.root, "casa", &site.canvas.id, away).unwrap();
    let (status, why) = site.place(&ana, &token, 90, 400).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(why.contains("archived meanwhile"), "{why}");
    // It can still be looked at, and there is nothing to move it with.
    let page = site.page(&ana, &canvas).await;
    assert!(page.contains("This canvas is archived") && page.contains(">Login</a>"));
    assert!(!page.contains("data-act=\"move\""));
    assert_eq!(site.area(), (10, 400));
}

#[tokio::test]
async fn the_pages_say_what_there_is() {
    let site = Site::new();
    let w = &site.w;
    let ana = site.session("ana");
    let list = site.page(&ana, "canvas").await;
    assert!(list.contains("aria-current=\"page\"") && list.contains(">Screens</a>"));
    assert!(
        list.contains("1 frame<") && !list.contains(">Archived<") && !list.contains("open comment")
    );
    let new = NewCanvas {
        name: "Old ones".into(),
        ..NewCanvas::default()
    };
    let old = canvas::create(&w.app, &w.ana, "casa", new).unwrap();
    let away = CanvasPatch {
        archived: Some(true),
        ..CanvasPatch::default()
    };
    canvas::update(&w.app, &w.ana, "casa", &old.id, away).unwrap();
    let list = site.page(&ana, "canvas/list").await;
    let (current, archived) = list.split_once(">Archived<").unwrap();
    assert!(current.contains(">Screens</a>") && archived.contains(">Old ones</a>"));

    // By its id it goes to its slug, and a frame that is archived is not on it.
    let answer = site
        .get(&format!("canvases/{}", site.canvas.id), &[("cookie", &ana)])
        .await;
    assert_eq!(header_of(&answer, "location"), "/w/casa/canvases/screens");
    let new = Publish {
        base_version: 1,
        body: Some("<h1>two</h1>".into()),
        summary: Some("a second one".into()),
        ..Publish::default()
    };
    versions::publish(&w.app, &w.ana, "casa", &site.frame.id, new).unwrap();
    let live = format!("canvases/{}/frames", site.canvas.id);
    assert!(
        site.page(&ana, &live)
            .await
            .contains("/versions/2/document?proof=")
    );
    let frame = format!("frames/{}", site.frame.id);
    let page = site.page(&ana, &frame).await;
    for text in [
        "published version 2",
        "a second one",
        "the first draft",
        "Show on the canvas",
        ">current<",
    ] {
        assert!(page.contains(text), "{text}");
    }
    let page = site.page(&ana, &format!("{frame}/versions/1")).await;
    assert!(
        page.contains("This is an old version") && page.contains("/versions/1/document?proof=")
    );
    assert!(!page.contains("/versions/2/document"));
    let away = FramePatch {
        archived: Some(true),
        ..FramePatch::default()
    };
    frames::update(&w.app, &w.ana, "casa", &site.frame.id, away).unwrap();
    assert!(!site.page(&ana, &live).await.contains("Login"));
    let page = site.page(&ana, &frame).await;
    assert!(page.contains("This frame is archived") && !page.contains("Show on the canvas"));

    // A card shows the frames linked to it, archived ones too, and the frame its cards.
    let new = NewCard {
        title: "Log in".into(),
        ..NewCard::default()
    };
    let card = cards::create(&w.app, &w.ana, "casa", new).unwrap().key;
    let back = FramePatch {
        archived: Some(false),
        ..FramePatch::default()
    };
    frames::update(&w.app, &w.ana, "casa", &site.frame.id, back).unwrap();
    links::link(&w.app, &w.ana, "casa", &card, &site.frame.id).unwrap();
    let page = site.page(&ana, &format!("cards/{card}")).await;
    let (_, linked) = page.split_once("<h2>Frames</h2>").unwrap();
    assert!(linked.contains(&format!("href=\"/w/casa/{frame}\">Login</a>")));
    let around = site.page(&ana, &format!("{frame}/around")).await;
    assert!(around.contains(&format!("href=\"/w/casa/cards/{card}\"")));

    // The feed leads to it.
    let feed = site.page(&ana, "activity").await;
    assert!(feed.contains(&format!("href=\"/w/casa/{frame}\"")));
    assert!(feed.contains(&format!("href=\"/w/casa/canvases/{}\"", site.canvas.id)));
}

#[tokio::test]
async fn canvases_are_of_a_project_by_the_rules_of_boards() {
    let site = Site::new();
    let w = &site.w;
    let ana = site.session("ana");
    assert!(!site.page(&ana, "canvas").await.contains("/p/"));
    let new = NewProject {
        name: "Site".into(),
        ..NewProject::default()
    };
    projects::create(&w.app, &w.root, "casa", new).unwrap();
    let answer = site.get("canvas", &[("cookie", &ana)]).await;
    assert_eq!(header_of(&answer, "location"), "/w/casa/p/casa/canvas");
    let page = site.page(&ana, "p/casa/canvas").await;
    assert!(page.contains(">Screens</a>") && page.contains("href=\"/w/casa/p/site/canvas\""));
    let page = site.page(&ana, "p/site/canvas").await;
    assert!(!page.contains("Screens") && page.contains("No canvas yet"));
    // What is under it names its project in the bar, and leads back to it.
    let page = site.page(&ana, "canvases/screens").await;
    assert!(page.contains("href=\"/w/casa/p/casa/canvas\""));
}
