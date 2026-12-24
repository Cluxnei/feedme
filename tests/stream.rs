mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World};
use feedme::Error;
use feedme::service::{Role, agents, auth, tokens, workspaces};
use http_body_util::BodyExt;
use serde_json::Value;

struct Stream(Body, String);

impl Stream {
    async fn open(w: &World, token: &str, query: &str, last_id: Option<i64>) -> Self {
        let mut request = Request::builder()
            .uri(format!("/api/v1/workspaces/casa/events/stream{query}"))
            .header(header::AUTHORIZATION, format!("Bearer {token}"));
        if let Some(id) = last_id {
            request = request.header("last-event-id", id);
        }
        let response = w.send(request.body(Body::empty()).unwrap()).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/event-stream"
        );
        Self(response.into_body(), String::new())
    }

    /// The next event, skipping keep-alives. None once the stream ended.
    async fn next(&mut self) -> Option<Value> {
        loop {
            while let Some(end) = self.1.find("\n\n") {
                let block: String = self.1.drain(..end + 2).collect();
                let field = |name| block.lines().find_map(|line: &str| line.strip_prefix(name));
                if let Some(data) = field("data: ") {
                    let event: Value = serde_json::from_str(data).unwrap();
                    assert_eq!(field("id: "), Some(event["id"].to_string().as_str()));
                    return Some(event);
                }
            }
            let frame = tokio::time::timeout(Duration::from_secs(5), self.0.frame());
            let frame = frame.await.expect("the stream went quiet")?.unwrap();
            self.1 += std::str::from_utf8(&frame.into_data().unwrap()).unwrap();
        }
    }

    async fn next_name(&mut self) -> String {
        let event = self.next().await.expect("the stream ended");
        event["payload"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }
}

fn rename(w: &World, workspace: &str, name: &str) {
    workspaces::rename(&w.app, &w.root, workspace, name).unwrap();
}

#[tokio::test]
async fn follows_only_its_workspace_from_now_on() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Viewer);
    let mut stream = Stream::open(&w, &agent.token, "", None).await;
    rename(&w, "loja", "other");
    rename(&w, "casa", "one");
    rename(&w, "casa", "two");
    assert_eq!(stream.next_name().await, "one");
    assert_eq!(stream.next_name().await, "two");
}

#[tokio::test]
async fn resumes_after_the_last_event_seen() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Viewer);
    let mut stream = Stream::open(&w, &agent.token, "", None).await;
    rename(&w, "casa", "seen");
    let seen = stream.next().await.unwrap()["id"].as_i64().unwrap();
    drop(stream);

    // More than one batch of the stream, with another workspace's events in between.
    for n in 0..230 {
        rename(&w, "casa", &format!("missed {n}"));
        if n % 50 == 0 {
            rename(&w, "loja", &format!("other {n}"));
        }
    }
    // The header, which a reconnecting browser sends, wins over the URL it first opened.
    let mut stream = Stream::open(&w, &agent.token, "?since=0", Some(seen)).await;
    for n in 0..230 {
        assert_eq!(stream.next_name().await, format!("missed {n}"));
    }
    rename(&w, "casa", "live again");
    assert_eq!(stream.next_name().await, "live again");
}

#[tokio::test]
async fn an_event_written_by_another_process_is_not_skipped() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Viewer);
    let mut stream = Stream::open(&w, &agent.token, "", None).await;
    // Unannounced here, as when an admin command runs beside the server.
    let elsewhere = feedme::App::open(feedme::Config::new(w.dir.path().join("test.db"))).unwrap();
    workspaces::rename(&elsewhere, &w.root, "casa", "elsewhere").unwrap();
    rename(&w, "casa", "here");
    assert_eq!(stream.next_name().await, "elsewhere");
    assert_eq!(stream.next_name().await, "here");
}

#[tokio::test]
async fn ends_with_the_token_or_the_agent() {
    let w = World::new();
    let revoked = w.agent("casa", "revoked", Role::Viewer);
    let retired = w.agent("casa", "retired", Role::Viewer);
    let mut first = Stream::open(&w, &revoked.token, "", None).await;
    let mut second = Stream::open(&w, &retired.token, "", None).await;

    tokens::revoke(&w.app, &w.root, "casa", "revoked", &revoked.token_id).unwrap();
    rename(&w, "casa", "secret");
    assert!(first.next().await.is_none());

    second.next().await.unwrap();
    second.next().await.unwrap();
    agents::deactivate(&w.app, &w.root, "casa", "retired").unwrap();
    assert!(second.next().await.is_none());
}

#[tokio::test]
async fn ends_when_the_server_shuts_down() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Viewer);
    let mut stream = Stream::open(&w, &agent.token, "", None).await;
    w.app.shut_down();
    assert!(stream.next().await.is_none());
}

#[tokio::test]
async fn refuses_strangers() {
    let w = World::new();
    let other = w.agent("loja", "other", Role::Admin);
    for (token, status) in [(other.token.as_str(), 404), ("nope", 401)] {
        let path = "/workspaces/casa/events/stream";
        assert_eq!(w.api(token, "GET", path, None).await.0.as_u16(), status);
    }
}

#[tokio::test]
async fn one_identity_holds_only_so_many_streams_at_once() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Viewer);
    // A second token of the same agent: it is the agent that is limited, not the token.
    let other_token = tokens::create(&w.app, &w.root, "casa", "bot", "second")
        .unwrap()
        .secret;
    let path = "/workspaces/casa/events/stream";
    // Up to the cap, all open, across both of the agent's tokens.
    let mut held = Vec::new();
    for n in 0..20 {
        let token = if n % 2 == 0 {
            &agent.token
        } else {
            &other_token
        };
        held.push(Stream::open(&w, token, "", None).await);
    }
    // One more from either token is refused, not left to pile up.
    let (status, answer) = w.api(&agent.token, "GET", path, None).await;
    assert_eq!(status.as_u16(), 429);
    assert_eq!(answer["error"]["code"], "rate_limited");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("20 event streams"), "{message}");
    assert_eq!(w.api(&other_token, "GET", path, None).await.0.as_u16(), 429);
    // Another agent is unaffected by the first one's streams.
    let other = w.agent("casa", "other", Role::Viewer);
    let _other = Stream::open(&w, &other.token, "", None).await;
    // Closing one of the agent's streams frees a place for it again.
    held.pop();
    tokio::task::yield_now().await;
    let _again = Stream::open(&w, &agent.token, "", None).await;
}

/// What the page's stream or the API's says next, a comment included.
async fn says(body: &mut Body) -> String {
    let frame = tokio::time::timeout(Duration::from_secs(60), body.frame());
    let frame = frame.await.expect("nothing for a minute");
    let data = frame.unwrap().unwrap().into_data().unwrap();
    String::from_utf8(data.to_vec()).unwrap()
}

/// And what it says when nothing happens: an agent that comes for the first time does.
async fn keeps_alive_with(body: &mut Body) -> String {
    loop {
        let said = says(body).await;
        if !said.starts_with("id: ") {
            return said;
        }
    }
}

/// The stream that the pages listen to.
async fn of_the_page(w: &World) -> Body {
    let session = auth::log_in(&w.app, "ana", PASSWORD, "test").unwrap();
    let request = Request::get("/w/casa/events")
        .header(header::COOKIE, format!("feedme_session={session}"))
        .body(Body::empty());
    let response = w.send(request.unwrap()).await;
    assert_eq!(response.status(), StatusCode::OK);
    response.into_body()
}

/// A browser tells a page nothing of a comment: the page would not know that its connection died. Clients of the API get
/// what they always did, since some take every event for one of the workspace.
#[tokio::test(start_paused = true)]
async fn a_page_hears_that_its_stream_lives_and_the_api_is_as_it_was() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Viewer);
    let mut page = of_the_page(&w).await;
    let mut api = Stream::open(&w, &agent.token, "", None).await.0;
    for _ in 0..3 {
        // Twice 15 s and some more is when a page takes it for dead.
        let began = tokio::time::Instant::now();
        assert_eq!(
            keeps_alive_with(&mut page).await,
            "event: ping\ndata: ping\n\n"
        );
        assert!(began.elapsed() <= Duration::from_secs(16));
        assert_eq!(keeps_alive_with(&mut api).await, ": ping\n\n");
    }
}

/// Whatever was missed comes before the first keep-alive, however fast or slow it is read.
#[tokio::test]
async fn what_was_missed_comes_first() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Viewer);
    rename(&w, "casa", "another name");
    for _ in 0..50 {
        let mut stream = Stream::open(&w, &agent.token, "?since=0", None).await.0;
        let first = says(&mut stream).await;
        assert!(first.starts_with("id: "), "{first}");
    }
}

/// A workspace with too many at work in it is no dead connection: whoever listens goes on hearing that it lives.
#[tokio::test(start_paused = true)]
async fn a_busy_workspace_is_not_silent() {
    let w = World::new();
    let mut page = of_the_page(&w).await;
    says(&mut page).await;
    // As many as are let in, and some who take the place of whoever gave up.
    let ended = Arc::new(AtomicBool::new(false));
    let crowd: Vec<_> = (0..40)
        .map(|_| {
            let (app, ana, ended) = (w.app.clone(), w.ana.clone(), Arc::clone(&ended));
            std::thread::spawn(move || {
                while !ended.load(Ordering::SeqCst) {
                    let _ = app.read(&ana, "casa", Role::Viewer, |_, _| {
                        while !ended.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Ok(())
                    });
                    std::thread::sleep(Duration::from_millis(1));
                }
            })
        })
        .collect();
    let busy = || {
        let read = w.app.read(&w.ana, "casa", Role::Viewer, |_, _| Ok(()));
        matches!(read, Err(Error::WorkspaceBusy))
    };
    while !busy() {}
    for _ in 0..3 {
        let began = tokio::time::Instant::now();
        assert_eq!(
            keeps_alive_with(&mut page).await,
            "event: ping\ndata: ping\n\n"
        );
        assert!(began.elapsed() <= Duration::from_secs(20));
    }
    assert!(busy());
    ended.store(true, Ordering::SeqCst);
    for one in crowd {
        one.join().unwrap();
    }
    // And its place was kept.
    rename(&w, "casa", "after all");
    while !says(&mut page).await.contains("after all") {}
}
