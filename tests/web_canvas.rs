//! The pages of canvases, and the one address that answers with what somebody wrote as a page that runs.

mod common;

use axum::body::Body;
use axum::http::{Request, Response, StatusCode, header};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use common::{PASSWORD, World, text};
use feedme::page::PageRequest;
use feedme::service::board::cards::{self, NewCard};
use feedme::service::board::frames as links;
use feedme::service::canvas::comments::{self, CommentPatch, NewComment, Thread};
use feedme::service::canvas::frames::{self, Frame, FramePatch, NewFrame};
use feedme::service::canvas::versions::{self, Publish};
use feedme::service::canvas::{self, Canvas, CanvasPatch, Kind, NewCanvas};
use feedme::service::projects::{self, NewProject};
use feedme::service::{Actor, Role, auth};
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

// ---- Comments ----

fn say(site: &Site, actor: &Actor, body: &str, point: Option<(f64, f64)>) -> String {
    let new = NewComment {
        body: body.into(),
        x: point.map(|(x, _)| x),
        y: point.map(|(_, y)| y),
        ..NewComment::default()
    };
    let made = comments::create(&site.w.app, actor, "casa", &site.frame.id, new);
    made.unwrap().comment.id
}

fn threads(site: &Site) -> Vec<Thread> {
    let (w, page) = (&site.w, PageRequest::default());
    let list = comments::list(&w.app, &w.ana, "casa", &site.frame.id, None, &page);
    list.unwrap().items
}

impl Site {
    /// Posts a form as a browser does, or as canvas.js, which gets JSON.
    async fn post(&self, cookie: &str, path: &str, form: &str, script: bool) -> Response<Body> {
        let mut request = Request::post(format!("/w/casa/frames/{}/{path}", self.frame.id))
            .header("cookie", cookie)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if script {
            request = request.header("accept", "application/json");
        }
        let request = request.body(Body::from(form.to_owned())).unwrap();
        self.w.send(request).await
    }

    /// The page of the frame, and the fields that a form of it has to have.
    async fn frame_page(&self, cookie: &str) -> (String, String) {
        let page = self
            .page(cookie, &format!("frames/{}", self.frame.id))
            .await;
        let csrf = csrf(&page);
        (
            page,
            format!("csrf={csrf}&author={}", self.w.ana.id().unwrap()),
        )
    }
}

#[tokio::test]
async fn members_comment_without_a_script() {
    let site = Site::new();
    let ana = site.session("ana");
    let (page, fields) = site.frame_page(&ana).await;
    let id = &site.frame.id;
    assert!(page.contains(&format!(
        "action=\"/w/casa/frames/{id}/comments?version=1\""
    )));
    let form = format!("{fields}&body=The+button+is+*grey*");
    let answer = site.post(&ana, "comments?version=1", &form, false).await;
    assert_eq!(answer.status(), StatusCode::SEE_OTHER);
    let thread = threads(&site).remove(0);
    let comment = &thread.comment.id;
    let at = format!("/w/casa/frames/{id}/comments/{comment}");
    assert_eq!(
        header_of(&answer, "location"),
        format!("{at}#comment-{comment}")
    );
    // The draft is the frame's, whatever version it was about.
    assert!(
        header_of(&answer, "set-cookie").contains(&format!(":/w/casa/frames/{id}/comments;")),
        "{:?}",
        answer.headers()
    );

    // Its page, with the frame, and a form for an answer.
    let here = format!("comments/{comment}");
    let page = site.page(&ana, &format!("frames/{id}/{here}")).await;
    assert!(page.contains("<em>grey</em>") && page.contains("<iframe"));
    assert!(page.contains("About the whole frame") && page.contains(">Resolve</button>"));
    let form = format!("{fields}&body=Which+one%3F");
    let answer = site.post(&ana, &here, &form, false).await;
    let reply = threads(&site)[0].replies[0].id.clone();
    assert_eq!(
        header_of(&answer, "location"),
        format!("{at}#comment-{reply}")
    );
    // One that is found by its answer is the same page.
    let page = site
        .page(&ana, &format!("frames/{id}/comments/{reply}"))
        .await;
    assert!(page.contains("<em>grey</em>") && page.contains("Which one?"));

    let edit = format!("comments/{reply}/edit");
    let page = site.page(&ana, &format!("frames/{id}/{edit}")).await;
    assert!(page.contains("\nWhich one?</textarea>"));
    let form = format!("{fields}&body=Which+of+them%3F");
    let answer = site.post(&ana, &edit, &form, false).await;
    assert_eq!(answer.status(), StatusCode::SEE_OTHER);
    assert_eq!(threads(&site)[0].replies[0].body, "Which of them?");

    let state = format!("{here}/state");
    let form = format!("{fields}&resolved=true");
    let answer = site.post(&ana, &state, &form, false).await;
    assert_eq!(header_of(&answer, "location"), at);
    assert!(threads(&site)[0].resolved_at.is_some());
    let page = site.page(&ana, &format!("frames/{id}/{here}")).await;
    assert!(page.contains("resolved this") && page.contains(">Reopen</button>"));
    let (page, _) = site.frame_page(&ana).await;
    let (open, resolved) = page.split_once("id=\"resolved-comments\"").unwrap();
    assert!(open.contains("No open comments.") && resolved.contains("<em>grey</em>"));
}

#[tokio::test]
async fn a_canvas_and_a_frame_have_the_pins() {
    let site = Site::new();
    let w = &site.w;
    let first = say(&site, &w.ana, "one", Some((0.25, 0.5)));
    say(&site, &w.ana, "all of it", None);
    let new = Publish {
        base_version: 1,
        body: Some("<h1>two</h1>".into()),
        ..Publish::default()
    };
    versions::publish(&w.app, &w.ana, "casa", &site.frame.id, new).unwrap();
    let third = say(&site, &w.ana, "three", Some((1.0, 0.0)));
    let resolved = CommentPatch {
        resolved: Some(true),
        body: None,
    };
    comments::update(&w.app, &w.ana, "casa", &site.frame.id, &third, resolved).unwrap();
    let rui = site.session("rui");
    let id = &site.frame.id;
    let old = format!(
        "<a class=\"pin old\" href=\"/w/casa/frames/{id}/comments/{first}\" data-comment=\"{first}\" data-x=\"0.25\" \
         data-y=\"0.5\" aria-label=\"Comment 1, by ana, made on version 1\""
    );
    let done = format!("<a class=\"pin done\" href=\"/w/casa/frames/{id}/comments/{third}\"");
    for path in [
        format!("canvases/{}", site.canvas.slug),
        format!("frames/{id}"),
        format!("frames/{id}/comments/{first}"),
    ] {
        let page = site.page(&rui, &path).await;
        let pins = page.split_once("class=\"pins\"").unwrap().1;
        assert!(page.contains(&old), "{path}: {}", &pins[..600]);
        assert!(page.contains(&done), "{path}");
        assert!(page.contains(">3</a>"), "{path}");
        // The one without a point has none, and the count of the frame has it.
        assert_eq!(page.matches("class=\"pin ").count(), 2, "{path}");
        assert!(page.contains("aria-label=\"2 open comments\""), "{path}");
    }
    // An old version has its own, and there they are not old.
    let page = site.page(&rui, &format!("frames/{id}/versions/1")).await;
    assert!(page.contains(&format!(
        "<a class=\"pin\" href=\"/w/casa/frames/{id}/comments/{first}\""
    )));
    assert!(!page.contains("class=\"pin done\""));
}

#[tokio::test]
async fn a_viewer_reads_comments_and_writes_none() {
    let site = Site::new();
    let comment = say(&site, &site.w.ana, "Read *me*", Some((0.1, 0.1)));
    let rui = site.session("rui");
    let id = &site.frame.id;
    for path in [
        format!("frames/{id}"),
        format!("frames/{id}/comments/{comment}"),
        format!("canvases/{}", site.canvas.slug),
    ] {
        let page = site.page(&rui, &path).await;
        for what in [
            "class=\"comment-form\"",
            "data-act=\"comment\"",
            "Resolve</button>",
            "id=\"canvas:new\"",
        ] {
            assert!(!page.contains(what), "{what} in {path}");
        }
        assert!(page.contains("id=\"canvas:talk\""), "{path}");
        if path.starts_with("frames") {
            assert!(page.contains("Read <em>me</em>"), "{path}");
            assert!(page.contains("Commenting is for members"), "{path}");
        }
    }
    let secret = rui.strip_prefix("feedme_session=").unwrap();
    let token = URL_SAFE_NO_PAD.encode(Sha256::digest(format!("csrf:{secret}")));
    let form = format!("csrf={token}&author=x&body=hello&resolved=true");
    for path in [
        "comments".to_owned(),
        format!("comments/{comment}"),
        format!("comments/{comment}/state"),
    ] {
        let answer = site.post(&rui, &path, &form, true).await;
        assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{path}");
        let why = text(answer).await;
        assert!(why.starts_with("\"Only members of the workspace"), "{why}");
        let answer = site.post(&rui, &path, &form, false).await;
        assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{path}");
    }
    let edit = format!("comments/{comment}/edit");
    let answer = site.post(&rui, &edit, &form, false).await;
    assert_eq!(answer.status(), StatusCode::FORBIDDEN);
    let stranger = site.session("outsider");
    let answer = site.post(&stranger, "comments", &form, true).await;
    assert_ne!(answer.status(), StatusCode::OK);
    let there = format!("frames/{id}/comments/{comment}");
    let answer = site.get(&there, &[("cookie", &stranger)]).await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    let all = threads(&site);
    assert_eq!((all.len(), all[0].replies.len()), (1, 0));
    assert!(all[0].resolved_at.is_none() && all[0].comment.edited_at.is_none());
}

#[tokio::test]
async fn a_comment_needs_the_token_and_is_its_author_s() {
    let site = Site::new();
    let ana = site.session("ana");
    let (_, fields) = site.frame_page(&ana).await;
    let agent = site.w.agent("casa", "codex", Role::Member);
    let comment = say(&site, &agent.actor, "mine", None);
    for path in [
        "comments".to_owned(),
        format!("comments/{comment}"),
        format!("comments/{comment}/state"),
    ] {
        let form = "csrf=x&author=other&body=forged&resolved=true";
        for script in [false, true] {
            let answer = site.post(&ana, &path, form, script).await;
            assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{path}");
        }
    }
    let edit = format!("comments/{comment}/edit");
    let page = format!("frames/{}/{edit}", site.frame.id);
    let answer = site.get(&page, &[("cookie", &ana)]).await;
    assert_eq!(answer.status(), StatusCode::FORBIDDEN);
    let form = format!("{fields}&body=not+mine");
    let answer = site.post(&ana, &edit, &form, false).await;
    assert_eq!(answer.status(), StatusCode::FORBIDDEN);
    let all = threads(&site);
    assert_eq!((all.len(), &*all[0].comment.body), (1, "mine"));
}

#[tokio::test]
async fn a_comment_that_is_not_taken_comes_back_and_says_why() {
    let site = Site::new();
    let w = &site.w;
    let ana = site.session("ana");
    let (_, fields) = site.frame_page(&ana).await;
    let at = "comments/at?version=1&x=0.25&y=0.5";
    let answer = site
        .post(&ana, at, &format!("{fields}&body=+"), false)
        .await;
    assert_eq!(answer.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = text(answer).await;
    assert!(page.contains("Write something."));
    assert!(page.contains("About a point of version 1."));
    // Sent again, it is still about the point.
    let action = format!(
        "action=\"/w/casa/frames/{}/comments/at?version=1&amp;x=0.25&amp;y=0.5\"",
        site.frame.id
    );
    assert!(page.contains(&action), "{page}");
    let answer = site.post(&ana, at, &format!("{fields}&body=+"), true).await;
    assert_eq!(text(answer).await, "\"Write something.\"");

    // From before the session was another one.
    let old = format!("csrf=old&author={}&body=kept+text", w.ana.id().unwrap());
    let answer = site.post(&ana, at, &old, true).await;
    assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
    let page = text(site.post(&ana, at, &old, false).await).await;
    assert!(page.contains("\nkept text</textarea>") && page.contains(&action));
    // And without one, it goes through the login.
    let page = text(site.post("", at, &old, false).await).await;
    assert!(page.contains("kept text") && page.contains("x=0.25&amp;y=0.5"));

    let form = format!("{fields}&body=kept+text");
    let archive_frame = |archived| {
        let patch = FramePatch {
            archived: Some(archived),
            ..FramePatch::default()
        };
        frames::update(&w.app, &w.ana, "casa", &site.frame.id, patch).unwrap();
    };
    let archive_canvas = |archived| {
        let patch = CanvasPatch {
            archived: Some(archived),
            ..CanvasPatch::default()
        };
        canvas::update(&w.app, &w.root, "casa", &site.canvas.id, patch).unwrap();
    };
    let comment = say(&site, &w.ana, "from before", None);
    let refused = async |why: &str| {
        for path in [at.to_owned(), format!("comments/{comment}")] {
            let answer = site.post(&ana, &path, &form, true).await;
            assert_eq!(answer.status(), StatusCode::CONFLICT, "{path}");
            assert_eq!(text(answer).await, format!("\"{why}\""));
            let page = text(site.post(&ana, &path, &form, false).await).await;
            assert!(page.contains(why) && page.contains("\nkept text</textarea>"));
        }
        // Its page says it before anybody writes.
        let (page, _) = site.frame_page(&ana).await;
        assert!(page.contains(why) && !page.contains("class=\"comment-form\""));
        assert!(!page.contains("data-act=\"comment\"") && page.contains("from before"));
    };
    archive_frame(true);
    refused("This frame is archived, so it takes no more comments.").await;
    archive_frame(false);
    archive_canvas(true);
    refused("The canvas of this frame is archived, so it takes no more comments.").await;
    archive_canvas(false);
    assert_eq!(threads(&site).len(), 1);

    let portuguese = Request::post(format!("/w/casa/frames/{}/{at}", site.frame.id))
        .header("cookie", &ana)
        .header("accept", "application/json")
        .header("accept-language", "pt-BR")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!("{fields}&body=")));
    let answer = w.send(portuguese.unwrap()).await;
    assert!(text(answer).await.contains("Escreva"));
}

#[tokio::test]
async fn what_tells_of_a_comment_leads_to_it() {
    let site = Site::new();
    let w = &site.w;
    let ana = site.session("ana");
    let card = NewCard {
        title: "Card".into(),
        ..NewCard::default()
    };
    cards::create(&w.app, &w.ana, "casa", card).unwrap();
    let comment = say(&site, &w.ana, "quokka, as in CAS-1", Some((0.5, 0.5)));
    let id = &site.frame.id;
    let link = format!("href=\"/w/casa/frames/{id}/comments/{comment}#comment-{comment}\"");
    for path in ["activity", "search?q=quokka", "cards/CAS-1"] {
        let page = site.page(&ana, path).await;
        assert!(page.contains(&link), "{path}: {page}");
    }
    let page = site
        .page(&ana, &format!("frames/{id}/comments/{comment}"))
        .await;
    assert!(page.contains(&format!("id=\"comment-{comment}\"")));
}
