//! What the instance's admins do about abuse: that it holds at once on every surface, only for who it is
//! about, and that nobody else can do it or see it.

mod common;

use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, Response, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::service::audit::{self, Via};
use feedme::service::board::cards::{self, NewCard};
use feedme::service::board::claims::{self, ClaimRequest};
use feedme::service::codes;
use feedme::service::suspensions::{self, Kind, NewSuspension, Outcome, Refusal};
use feedme::service::{Actor, Role, agents, auth, events, members, users, workspaces};
use feedme::{App, Config, Error, Result};
use http_body_util::BodyExt;
use serde_json::{Value, json};

const WHY: &str = "Too much <noise>";

fn new() -> NewSuspension {
    NewSuspension {
        reason: WHY.into(),
        note: Some("only for admins".into()),
        ..NewSuspension::default()
    }
}

fn try_suspend(w: &World, by: &Actor, kind: Kind, name: &str) -> Result<Outcome> {
    suspensions::suspend(&w.app, by, Via::Web, kind, name, new())
}

fn suspend(w: &World, kind: Kind, name: &str) -> Outcome {
    try_suspend(w, &w.root, kind, name).unwrap()
}

fn reinstate(w: &World, kind: Kind, name: &str) {
    suspensions::reinstate(&w.app, &w.root, Via::Web, kind, name, "sorted out", None).unwrap();
}

fn log_in(w: &World, username: &str) -> String {
    let secret = auth::log_in(&w.app, username, PASSWORD, "test").unwrap();
    format!("feedme_session={secret}")
}

async fn web(
    w: &World,
    cookie: &str,
    method: &str,
    path: &str,
    form: &[(&str, &str)],
) -> Response<Body> {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(serde_urlencoded::to_string(form).unwrap()))
        .unwrap();
    w.send(request).await
}

async fn page(w: &World, cookie: &str, path: &str) -> (u16, String) {
    let response = web(w, cookie, "GET", path, &[]).await;
    (response.status().as_u16(), text(response).await)
}

async fn mcp(w: &World, token: &str, tool: &str, arguments: Value) -> (u16, Value) {
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": tool, "arguments": arguments },
    });
    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header(header::HOST, "feedme.example.com")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .body(Body::from(call.to_string()))
        .unwrap();
    let response = w.send(request).await;
    let status = response.status().as_u16();
    (status, serde_json::from_str(&text(response).await).unwrap())
}

/// Opens a stream and reads its first keep-alive, so that it is under way.
async fn stream(w: &World, request: axum::http::request::Builder, alive: &str) -> Body {
    let response = w.send(request.body(Body::empty()).unwrap()).await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body();
    let first = body.frame().await.unwrap().unwrap().into_data().unwrap();
    assert!(first.starts_with(alive.as_bytes()), "{first:?}");
    body
}

async fn agent_stream(w: &World, workspace: &str, token: &str) -> Body {
    let request = Request::builder()
        .uri(format!("/api/v1/workspaces/{workspace}/events/stream"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    stream(w, request, ":").await
}

async fn person_stream(w: &World, cookie: &str) -> Body {
    let request = Request::builder()
        .uri("/w/casa/events")
        .header(header::COOKIE, cookie);
    stream(w, request, "event: ping").await
}

/// The stream is over, well before its next heartbeat, and says nothing more.
async fn ends(mut stream: Body) {
    let next = tokio::time::timeout(Duration::from_secs(5), stream.frame()).await;
    assert!(next.expect("the stream is still open").is_none());
}

/// An agent that `username` answers for, and its token.
fn agent_of(w: &World, username: &Actor, workspace: &str, name: &str) -> (String, String) {
    let agent = agents::create(&w.app, username, workspace, name, Role::Member).unwrap();
    let created =
        feedme::service::tokens::create(&w.app, username, workspace, name, "test").unwrap();
    (agent.id, created.secret)
}

fn claim(w: &World, agent: &Actor, title: &str) -> String {
    let card = NewCard {
        title: title.into(),
        ..NewCard::default()
    };
    let key = cards::create(&w.app, &w.root, "casa", card).unwrap().key;
    let request = ClaimRequest {
        card: Some(key.clone()),
        ..ClaimRequest::default()
    };
    claims::claim(&w.app, agent, "casa", request).unwrap();
    key
}

fn suspended<T: std::fmt::Debug>(result: Result<T>) -> bool {
    matches!(result, Err(Error::Suspended(_)))
}

// ---- What it reaches ----

#[tokio::test]
async fn a_person_is_out_at_once_and_is_told_why() {
    let w = World::new();
    let cookie = log_in(&w, "ana");
    let open = person_stream(&w, &cookie).await;
    assert_eq!(page(&w, &cookie, "/w/casa/board").await.0, 200);

    let outcome = suspend(&w, Kind::User, "ana");
    ends(open).await;
    for path in [
        "/",
        "/workspaces",
        "/w/casa/board",
        "/w/casa/board/columns",
        "/w/loja/board",
        "/admin",
    ] {
        let (status, html) = page(&w, &cookie, path).await;
        assert_eq!(status, 403, "{path}");
        assert!(html.contains("Your account is suspended"), "{html}");
        assert!(html.contains("Too much &lt;noise&gt;"), "{html}");
        assert!(html.contains(outcome.suspension.reference()));
        assert!(!html.contains("only for admins"));
    }
    let comment = [("csrf", "x"), ("body", "hi")];
    let refused = web(&w, &cookie, "POST", "/w/casa/cards/X-1", &comment).await;
    assert!(text(refused).await.contains("Your account is suspended"));
    assert_eq!(page(&w, &cookie, "/w/casa/events").await.0, 403);
    // Below the surfaces too, for a request that was already past them.
    assert!(suspended(workspaces::get(&w.app, &w.ana, "casa")));

    // Logging in tells who has the password, and nobody else.
    assert!(suspended(auth::log_in(&w.app, "ana", PASSWORD, "a")));
    let wrong = auth::log_in(&w.app, "ana", "not the password", "a");
    assert!(matches!(wrong, Err(Error::Unauthenticated)));
    // The form is there for another account.
    assert_eq!(page(&w, &cookie, "/login").await.0, 200);

    // Everybody else goes on.
    let other = log_in(&w, "rui");
    assert_eq!(page(&w, &other, "/w/casa/board").await.0, 200);

    // The sessions of before stay closed.
    reinstate(&w, Kind::User, "ana");
    let (status, _) = page(&w, &cookie, "/w/casa/board").await;
    assert_eq!(status, 303);
    let again = log_in(&w, "ana");
    assert_eq!(page(&w, &again, "/w/casa/board").await.0, 200);
}

#[tokio::test]
async fn a_persons_agents_stop_with_them_in_every_workspace() {
    let w = World::new();
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    members::set(&w.app, &w.root, "loja", "ana", Role::Admin).unwrap();
    let (id, here) = agent_of(&w, &w.ana, "casa", "here");
    let (_, there) = agent_of(&w, &w.ana, "loja", "there");
    let (_, apart) = agent_of(&w, &w.ana, "casa", "apart");
    let other = w.agent("casa", "other", Role::Member);
    let key = claim(&w, &Actor::agent(&id), "work");
    let open = agent_stream(&w, "loja", &there).await;
    suspend(&w, Kind::Agent, "casa/apart");

    let outcome = suspend(&w, Kind::User, "ana");
    assert_eq!(outcome.claims_released, 1);
    assert!(outcome.without_admin.is_empty());
    ends(open).await;
    for token in [&here, &there] {
        let (status, answer) = w.api(token, "GET", "/me", None).await;
        assert_eq!(status, 403);
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(message.starts_with("the person this agent answers to is suspended"));
        // Whoever reads what the agent says may not be that person.
        assert!(!answer.to_string().contains("noise"));
        assert_eq!(answer["error"]["suspension"]["reason"], Value::Null);
    }
    assert_eq!(w.api(&other.token, "GET", "/me", None).await.0, 200);
    let card = cards::get(&w.app, &other.actor, "casa", &key).unwrap();
    assert!(card.claim.is_none());

    // They come back with the person, except the one that was suspended by itself.
    reinstate(&w, Kind::User, "ana");
    assert_eq!(w.api(&here, "GET", "/me", None).await.0, 200);
    assert_eq!(w.api(&apart, "GET", "/me", None).await.0, 403);
}

#[tokio::test]
async fn an_agent_is_told_to_stop_on_every_surface() {
    let mut config = Config::new("");
    let w = World::new();
    config.database = w.dir.path().join("test.db");
    config.contact = Some("abuse@example.org".into());
    let w = World {
        app: App::open(config).unwrap(),
        ..w
    };
    let agent = w.agent("casa", "bot", Role::Admin);
    let other = w.agent("casa", "other", Role::Member);
    let key = claim(&w, &agent.actor, "work");
    let open = agent_stream(&w, "casa", &agent.token).await;

    let outcome = suspend(&w, Kind::Agent, "casa/bot");
    assert_eq!(outcome.claims_released, 1);
    let mut open = open;
    // At most the release of its own card was on its way: it is not.
    let next = tokio::time::timeout(Duration::from_secs(5), open.frame()).await;
    assert!(next.unwrap().is_none());

    for (method, path, body) in [
        ("GET", "/me", None),
        ("GET", "/workspaces", None),
        ("GET", "/workspaces/casa/events/stream", None),
        ("GET", "/workspaces/casa/cards", None),
        (
            "POST",
            "/workspaces/casa/cards",
            Some(json!({ "title": "x" })),
        ),
        ("GET", "/workspaces/loja/cards", None),
    ] {
        let (status, answer) = w.api(&agent.token, method, path, body).await;
        assert_eq!(status, 403, "{path}");
        let error = &answer["error"];
        assert_eq!(error["code"], "suspended");
        assert_eq!(
            error["suspension"]["reference"],
            outcome.suspension.reference()
        );
        let message = error["message"].as_str().unwrap();
        for part in [WHY, "tell your user", "Do not retry", "abuse@example.org"] {
            assert!(message.contains(part), "{part} in {message}");
        }
    }
    // As the answer of a tool, which is what a model reads; never as a refused connection.
    for (tool, arguments) in [
        ("overview", json!({})),
        ("claim_card", json!({ "card": key })),
    ] {
        let (status, answer) = mcp(&w, &agent.token, tool, arguments).await;
        assert_eq!(status, 200);
        assert_eq!(answer["result"]["isError"], true, "{answer}");
        let said = answer["result"]["content"][0]["text"].as_str().unwrap();
        assert!(said.starts_with("this agent is suspended") && said.contains("Do not retry"));
        assert!(!said.contains(&key));
    }

    // Its card is free, and the log says that feedme let go of it.
    let released = &events::list(
        &w.app,
        &w.root,
        "casa",
        &Default::default(),
        &Default::default(),
    )
    .unwrap()
    .items[0];
    assert_eq!(
        (released.verb.as_str(), released.actor.kind.as_str()),
        ("released", "system")
    );
    let request = ClaimRequest {
        card: Some(key),
        ..ClaimRequest::default()
    };
    assert!(
        claims::claim(&w.app, &other.actor, "casa", request)
            .unwrap()
            .is_some()
    );

    reinstate(&w, Kind::Agent, "casa/bot");
    assert_eq!(w.api(&agent.token, "GET", "/me", None).await.0, 200);
    let (_, answer) = mcp(&w, &agent.token, "overview", json!({})).await;
    assert_ne!(answer["result"]["isError"], true);
}

/// Its claims were released: what was meant for it must not wait for it, either.
#[test]
fn others_take_the_cards_of_an_agent_that_is_suspended() {
    let w = World::new();
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    agent_of(&w, &w.ana, "casa", "helper");
    let bot = w.agent("casa", "bot", Role::Member);
    let assigned = |to: &str| {
        let card = NewCard {
            title: format!("For {to}"),
            assignee: Some(to.into()),
            ..NewCard::default()
        };
        cards::create(&w.app, &w.root, "casa", card).unwrap().key
    };
    let (helpers, _anas) = (assigned("helper"), assigned("ana"));
    let ready = || cards::count_available(&w.app, &bot.actor, "casa").unwrap();
    assert_eq!(ready(), 0);
    // It alone; or with its person, whose own cards stay theirs.
    for (kind, name) in [(Kind::Agent, "casa/helper"), (Kind::User, "ana")] {
        suspend(&w, kind, name);
        assert_eq!(ready(), 1, "{name}");
        let next = claims::claim(&w.app, &bot.actor, "casa", ClaimRequest::default());
        assert_eq!(next.unwrap().unwrap().key, helpers, "{name}");
        claims::release(&w.app, &bot.actor, "casa", &helpers).unwrap();
        reinstate(&w, kind, name);
        assert_eq!(ready(), 0, "{name}");
    }
    // One that ended by the clock is over here, too.
    suspend(&w, Kind::Agent, "casa/helper");
    w.execute("UPDATE suspensions SET until = 1", []).unwrap();
    assert_eq!(ready(), 0);
}

#[tokio::test]
async fn a_workspace_stops_for_everyone_in_it_and_shows_nobody_else() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Member);
    let elsewhere = w.agent("loja", "bot", Role::Member);
    let (root, ana, outsider) = (
        log_in(&w, "root"),
        log_in(&w, "ana"),
        log_in(&w, "outsider"),
    );
    let (person, machine) = (
        person_stream(&w, &ana).await,
        agent_stream(&w, "casa", &agent.token).await,
    );
    suspend(&w, Kind::Workspace, "casa");
    ends(person).await;
    ends(machine).await;

    // Its admins too, the instance's included: they have /admin.
    for cookie in [&root, &ana] {
        let (status, html) = page(&w, cookie, "/w/casa/board").await;
        assert_eq!(status, 403);
        assert!(html.contains("This workspace is suspended") && html.contains("&lt;noise&gt;"));
        assert_eq!(page(&w, cookie, "/workspaces").await.0, 200);
    }
    let (status, html) = page(&w, &outsider, "/w/casa/board").await;
    assert!(status == 404 && !html.contains("suspended"));
    let (status, answer) = w
        .api(&agent.token, "GET", "/workspaces/casa/cards", None)
        .await;
    assert_eq!(
        (status.as_u16(), &answer["error"]["code"]),
        (403, &json!("suspended"))
    );
    let (status, answer) = w
        .api(&elsewhere.token, "GET", "/workspaces/casa/cards", None)
        .await;
    assert_eq!(
        (status.as_u16(), &answer["error"]["code"]),
        (404, &json!("not_found"))
    );

    assert_eq!(w.api(&elsewhere.token, "GET", "/me", None).await.0, 200);
    assert_eq!(page(&w, &root, "/w/loja/board").await.0, 200);
    // The operator can still set it right.
    members::set(&w.app, &Actor::System, "casa", "ana", Role::Admin).unwrap();
    reinstate(&w, Kind::Workspace, "casa");
    assert_eq!(page(&w, &ana, "/w/casa/board").await.0, 200);
}

#[tokio::test]
async fn it_ends_by_the_clock() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Member);
    let until = suspensions::parse_end("2999-01-01").unwrap();
    let ending = NewSuspension {
        until: Some(until),
        ..new()
    };
    suspensions::suspend(&w.app, &w.root, Via::Web, Kind::Agent, "casa/bot", ending).unwrap();
    let (_, answer) = w.api(&agent.token, "GET", "/me", None).await;
    assert_eq!(
        answer["error"]["suspension"]["until"],
        "2999-01-01T00:00:00Z"
    );
    w.execute("UPDATE suspensions SET until = 1", []).unwrap();
    assert_eq!(w.api(&agent.token, "GET", "/me", None).await.0, 200);
    let all = suspensions::list(&w.app, &w.root, &Default::default()).unwrap();
    assert!(all.items.is_empty());
    let over = suspensions::reinstate(
        &w.app,
        &w.root,
        Via::Web,
        Kind::Agent,
        "casa/bot",
        "x",
        None,
    );
    assert!(matches!(
        over,
        Err(Error::Suspending(Refusal::NotSuspended))
    ));
    // And it can be suspended again.
    suspend(&w, Kind::Agent, "casa/bot");
    assert_eq!(w.api(&agent.token, "GET", "/me", None).await.0, 403);

    let past = NewSuspension {
        until: Some(feedme::time::Timestamp(1)),
        ..new()
    };
    let refused = suspensions::suspend(&w.app, &w.root, Via::Web, Kind::User, "ana", past);
    assert!(matches!(
        refused,
        Err(Error::Invalid { field: "until", .. })
    ));
}

#[test]
fn a_ban_keeps_the_username() {
    let w = World::new();
    let ban = || NewSuspension { ban: true, ..new() };
    let by =
        |kind, name: &str, new| suspensions::suspend(&w.app, &w.root, Via::Web, kind, name, new);
    assert!(matches!(
        by(Kind::Workspace, "casa", ban()),
        Err(Error::Suspending(Refusal::OnlyPeopleAreBanned))
    ));
    let ending = NewSuspension {
        until: Some(feedme::time::Timestamp(i64::MAX)),
        ..ban()
    };
    assert!(matches!(
        by(Kind::User, "ana", ending),
        Err(Error::Invalid { field: "until", .. })
    ));
    by(Kind::User, "ana", new()).unwrap();
    by(Kind::User, "ana", ban()).unwrap();
    assert_eq!(
        w.count("SELECT count(*) FROM suspensions WHERE lifted_at IS NULL"),
        1
    );
    assert!(suspended(auth::log_in(&w.app, "ana", PASSWORD, "a")));

    // As when accounts can be deleted or renamed.
    let raw = w.raw();
    raw.execute(
        "UPDATE users SET username = 'gone' WHERE username = 'ana'",
        [],
    )
    .unwrap();
    let ana = || {
        let new = users::NewUser {
            username: "ana".into(),
            display_name: None,
            password: PASSWORD.into(),
            is_admin: false,
        };
        users::create(&w.app, &w.root, new)
    };
    let refused = ana().unwrap_err();
    // The same as for any name that is taken.
    assert_eq!(refused.to_string(), "this username is taken");
    assert_eq!(refused.code(), "conflict");
    reinstate(&w, Kind::User, "gone");
    ana().unwrap();
}

/// What is in a conversation must not get around it: neither while it holds nor afterwards.
#[test]
fn one_time_codes_end_with_a_suspension() {
    let w = World::new();
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    w.agent("casa", "theirs", Role::Member);
    let (helper, _) = agent_of(&w, &w.ana, "casa", "helper");
    agents::set_role(&w.app, &w.root, "casa", "helper", Role::Admin).unwrap();
    let helper = Actor::agent(helper);
    let code = |by: &Actor, agent: &str| codes::create(&w.app, by, "casa", agent).unwrap().code;
    let works = |code: &str| codes::exchange(&w.app, code, code).is_ok();
    let tokens = || w.count("SELECT count(*) FROM agent_tokens WHERE revoked_at IS NULL");
    // Who is suspended, and codes that this ends: made by them, by their agent, or for one that stops.
    for (kind, name, made) in [
        (Kind::Agent, "casa/theirs", vec![(&w.root, "theirs")]),
        (
            Kind::Agent,
            "casa/helper",
            vec![(&helper, "theirs"), (&w.root, "helper")],
        ),
        (
            Kind::User,
            "ana",
            vec![(&w.ana, "theirs"), (&helper, "theirs"), (&w.root, "helper")],
        ),
        (
            Kind::Workspace,
            "casa",
            vec![(&w.root, "theirs"), (&w.ana, "helper")],
        ),
    ] {
        let codes: Vec<String> = made.iter().map(|(by, agent)| code(by, agent)).collect();
        let before = tokens();
        suspend(&w, kind, name);
        for code in &codes {
            let refused = codes::exchange(&w.app, code, code).err().unwrap();
            // As any code that does not work, whatever the reason.
            assert_eq!(refused.code(), "forbidden", "{name}");
            assert!(refused.to_string().contains("does not work"), "{refused}");
        }
        assert_eq!(tokens(), before, "{name}");
        reinstate(&w, kind, name);
        assert!(!codes.iter().any(|code| works(code)), "{name}");
    }
    // Nobody else makes one while it holds, either.
    let refused = |agent: &str| {
        let made = codes::create(&w.app, &w.root, "casa", agent);
        matches!(made, Err(Error::Suspending(Refusal::AgentSuspended)))
    };
    suspend(&w, Kind::Agent, "casa/theirs");
    assert!(refused("theirs"));
    reinstate(&w, Kind::Agent, "casa/theirs");
    suspend(&w, Kind::User, "ana");
    assert!(refused("helper"));
    // And others are as good as ever.
    assert!(works(&code(&w.root, "theirs")));
}

// ---- Who may ----

#[test]
fn only_an_active_instance_admin_may() {
    let w = World::new();
    // Admin of the workspace, and answering to the instance's admin: an agent all the same.
    let agent = w.agent("casa", "boss", Role::Admin);
    members::set(&w.app, &w.root, "casa", "rui", Role::Admin).unwrap();
    for actor in [&agent.actor, &w.ana, &w.rui, &w.outsider] {
        for (kind, name) in [
            (Kind::User, "ana"),
            (Kind::Agent, "casa/boss"),
            (Kind::Workspace, "casa"),
            (Kind::User, "nobody"),
        ] {
            assert!(matches!(
                try_suspend(&w, actor, kind, name),
                Err(Error::Forbidden(_))
            ));
            let lifted = suspensions::reinstate(&w.app, actor, Via::Web, kind, name, "x", None);
            assert!(matches!(lifted, Err(Error::Forbidden(_))));
            assert!(suspensions::about(&w.app, actor, kind, name).is_err());
        }
        assert!(suspensions::list(&w.app, actor, &Default::default()).is_err());
        assert!(suspensions::without_admin(&w.app, actor).is_err());
        assert!(audit::list(&w.app, actor, None, &Default::default()).is_err());
    }
    assert_eq!(w.count("SELECT count(*) FROM suspensions"), 0);
    assert_eq!(w.count("SELECT count(*) FROM audit"), 0);
}

#[test]
fn nobody_suspends_themselves_or_the_last_admin() {
    let w = World::new();
    assert!(matches!(
        try_suspend(&w, &w.root, Kind::User, "root"),
        Err(Error::Suspending(Refusal::Yourself))
    ));
    assert!(matches!(
        try_suspend(&w, &Actor::System, Kind::User, "root"),
        Err(Error::Suspending(Refusal::LastAdmin))
    ));
    let new = users::NewUser {
        username: "second".into(),
        display_name: None,
        password: PASSWORD.into(),
        is_admin: true,
    };
    let second = Actor::user(users::create(&w.app, &w.root, new).unwrap().id);
    try_suspend(&w, &second, Kind::User, "root").unwrap();
    // Suspended, an admin can do nothing: not even lift it.
    let lifted = suspensions::reinstate(&w.app, &w.root, Via::Web, Kind::User, "root", "x", None);
    assert!(suspended(lifted));
    assert!(suspended(try_suspend(&w, &w.root, Kind::User, "second")));
    // The one left is the last, though another account has the mark.
    assert!(matches!(
        try_suspend(&w, &Actor::System, Kind::User, "second"),
        Err(Error::Suspending(Refusal::LastAdmin))
    ));
}

#[test]
fn a_workspace_left_without_an_admin_is_named() {
    let w = World::new();
    workspaces::create(&w.app, &w.root, "sitio", "Sitio", feedme::Language::English).unwrap();
    for slug in ["casa", "sitio"] {
        members::set(&w.app, &w.root, slug, "ana", Role::Admin).unwrap();
    }
    members::remove(&w.app, &w.root, "sitio", "root").unwrap();
    members::set(&w.app, &w.ana, "sitio", "rui", Role::Member).unwrap();
    // casa still has root.
    assert_eq!(suspend(&w, Kind::User, "ana").without_admin, ["sitio"]);
    assert_eq!(
        suspensions::without_admin(&w.app, &w.root).unwrap(),
        ["sitio"]
    );
    // It goes on for the others.
    workspaces::get(&w.app, &w.rui, "sitio").unwrap();
    // Who is suspended does not count as the admin that a workspace has to keep.
    let last = members::remove(&w.app, &w.root, "casa", "root");
    assert!(matches!(last, Err(Error::Conflict(_))));
    members::set(&w.app, &Actor::System, "sitio", "rui", Role::Admin).unwrap();
    assert!(
        suspensions::without_admin(&w.app, &w.root)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn everything_is_in_an_audit_log_that_does_not_change() {
    let w = World::new();
    let (root, page) = (&w.root, Default::default());
    suspend(&w, Kind::User, "ana");
    let ban = NewSuspension { ban: true, ..new() };
    suspensions::suspend(&w.app, root, Via::Cli, Kind::User, "ana", ban).unwrap();
    reinstate(&w, Kind::User, "ana");
    suspend(&w, Kind::Workspace, "loja");
    let log = audit::list(&w.app, root, None, &page).unwrap().items;
    let said: Vec<_> = log
        .iter()
        .map(|entry| {
            (
                entry.actor.as_str(),
                entry.via.as_str(),
                entry.action.as_str(),
                entry.subject.name.as_str(),
                entry.reason.as_str(),
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            ("root", "web", "suspended", "loja", WHY),
            ("root", "web", "reinstated", "ana", "sorted out"),
            ("root", "cli", "banned", "ana", WHY),
            ("root", "web", "suspended", "ana", WHY),
        ]
    );
    assert!(log[2].details["replaces"].is_string());
    let of_ana = Some((Kind::User, w.ana.id().unwrap()));
    assert_eq!(
        audit::list(&w.app, root, of_ana, &page)
            .unwrap()
            .items
            .len(),
        3
    );
    for sql in ["UPDATE audit SET reason = 'x'", "DELETE FROM audit"] {
        let error = w.execute(sql, []).unwrap_err();
        assert!(error.to_string().contains("append-only"), "{error}");
    }
    // The workspaces' own logs do not tell.
    assert_eq!(
        w.count("SELECT count(*) FROM events WHERE payload LIKE '%noise%'"),
        0
    );
}

// ---- /admin ----

const PATHS: [&str; 9] = [
    "/admin/reports",
    "/admin/reports?closed=true",
    "/admin/usage",
    "/admin",
    "/admin/log",
    "/admin/find?kind=user&name=ana",
    "/admin/users/ana",
    "/admin/workspaces/casa",
    "/admin/agents/casa/bot",
];

#[tokio::test]
async fn the_admin_pages_do_not_exist_for_anybody_else() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Admin);
    members::set(&w.app, &w.root, "casa", "rui", Role::Admin).unwrap();
    let (_, nothing) = page(&w, "", "/nothing").await;
    let mut cookies = vec![String::new(), "feedme_session=made-up".into()];
    cookies.extend(["ana", "rui", "outsider"].map(|name| log_in(&w, name)));
    for path in PATHS {
        for cookie in &cookies {
            assert_eq!(
                page(&w, cookie, path).await,
                (404, nothing.clone()),
                "{path}"
            );
            let form = [
                ("action", "suspend"),
                ("reason", "x"),
                ("password", PASSWORD),
            ];
            let status = web(&w, cookie, "POST", path, &form).await.status();
            assert!([404, 405].contains(&status.as_u16()), "{path}: {status}");
        }
        // A token is no session, and the API has none of it.
        let (status, _) = w.api(&agent.token, "GET", path, None).await;
        assert_eq!(status, 404, "{path}");
    }
    assert_eq!(w.count("SELECT count(*) FROM suspensions"), 0);
    let root = log_in(&w, "root");
    for path in PATHS {
        let status = page(&w, &root, path).await.0;
        assert!([200, 303].contains(&status), "{path}: {status}");
    }
}

#[tokio::test]
async fn an_admin_suspends_and_reinstates_on_the_web() {
    let w = World::new();
    let root = log_in(&w, "root");
    let (_, html) = page(&w, &root, "/admin/users/ana").await;
    let (_, rest) = html.split_once("name=\"csrf\" value=\"").unwrap();
    let csrf = rest.split('"').next().unwrap();
    let post = async |path: &str, form: &[(&str, &str)]| {
        let mut form = form.to_vec();
        form.push(("csrf", csrf));
        let response = web(&w, &root, "POST", path, &form).await;
        (response.status().as_u16(), text(response).await)
    };
    let ana = "/admin/users/ana";
    let filled = |action, password| {
        [
            ("action", action),
            ("reason", "Flood"),
            ("note", "zz note"),
            ("until", ""),
            ("password", password),
        ]
    };

    let (status, html) = post(ana, &filled("suspend", "a wrong password")).await;
    assert!(
        status == 422 && html.contains("not your password"),
        "{html}"
    );
    // What was typed is still there, but for the password.
    assert!(html.contains("value=\"Flood\"") && !html.contains("a wrong password"));
    let no_token = web(&w, &root, "POST", ana, &filled("suspend", PASSWORD)).await;
    assert!(no_token.status().is_client_error());
    let (status, html) = post("/admin/users/root", &filled("suspend", PASSWORD)).await;
    assert!(status == 409 && html.contains("cannot suspend yourself"));
    // Each refusal is about what was wrong.
    w.agent("casa", "bot", Role::Member);
    for (path, action, field, typed, says, not) in [
        (ana, "suspend", 1, " ", "Say why", "characters"),
        (ana, "suspend", 3, "2020-01-31", "a day to come", "a ban"),
        (
            "/admin/agents/casa/bot",
            "suspend",
            3,
            "2020-01-31",
            "a day to come",
            "a ban",
        ),
        (ana, "ban", 3, "2999-01-31", "a ban has none", "Leave it"),
    ] {
        let mut form = filled(action, PASSWORD);
        form[field].1 = typed;
        let (status, html) = post(path, &form).await;
        let (_, said) = html.split_once("role=\"alert\"").expect("a refusal");
        let said = said.split("</p>").next().unwrap();
        assert!(status == 422 && said.contains(says), "{typed}: {said}");
        assert!(!said.contains(not), "{typed}: {said}");
    }
    assert_eq!(w.count("SELECT count(*) FROM audit"), 0);

    assert_eq!(post(ana, &filled("suspend", PASSWORD)).await.0, 303);
    let (_, html) = page(&w, &root, "/admin").await;
    assert!(html.contains("href=\"/admin/users/ana\"") && html.contains("Flood"));
    let (_, html) = page(&w, &root, ana).await;
    assert!(html.contains("zz note") && html.contains("Reinstate"));
    assert_eq!(post(ana, &filled("ban", PASSWORD)).await.0, 303);
    let (_, html) = page(&w, &root, "/admin/log").await;
    assert!(html.contains("banned ") && !html.contains("command line"));
    let done = post(ana, &[("action", "reinstate"), ("reason", "ok")]).await;
    assert_eq!(done.0, 303);
    let again = post(ana, &[("action", "reinstate"), ("reason", "ok")]).await;
    assert_eq!(again.0, 409);
    log_in(&w, "ana");

    // Guesses at the password are counted as failed logins are.
    for _ in 0..5 {
        post(ana, &filled("suspend", "a wrong password")).await;
    }
    assert_eq!(post(ana, &filled("suspend", PASSWORD)).await.0, 429);
}

#[test]
fn a_suspension_does_not_take_the_place_of_a_ban_by_accident() {
    let w = World::new();
    let until = Some(suspensions::parse_end("2999-12-30").unwrap());
    let ban = NewSuspension { ban: true, ..new() };
    let put = |new| suspensions::suspend(&w.app, &w.root, Via::Cli, Kind::User, "ana", new);
    let banned = put(ban.clone()).unwrap().suspension;

    let refused = put(NewSuspension { until, ..new() });
    let Err(Error::Suspending(Refusal::Banned { since, by })) = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!((*since, by.as_str()), (banned.created_at, "root"));
    let holds = || {
        let about = suspensions::about(&w.app, &w.root, Kind::User, "ana").unwrap();
        about.suspension
    };
    assert_eq!(holds().unwrap().id, banned.id);
    assert_eq!(w.count("SELECT count(*) FROM audit"), 1);

    // Another ban is no less of one, and whoever saw this one may change it.
    let banned = put(ban).unwrap().suspension;
    let shown = Some(banned.reference().to_owned());
    let seen = NewSuspension {
        until,
        shown: shown.clone(),
        ..new()
    };
    let suspended = put(seen.clone()).unwrap().suspension;
    assert!(!holds().unwrap().ban);

    // What was seen is not there any more: nothing changes, whatever it is that holds.
    let changed = |done: Result<()>| {
        assert!(
            matches!(done, Err(Error::Suspending(Refusal::Changed))),
            "{done:?}"
        );
        assert_eq!(holds().unwrap().id, suspended.id);
    };
    changed(put(seen.clone()).map(|_| ()));
    changed(
        put(NewSuspension {
            shown: Some(String::new()),
            ..new()
        })
        .map(|_| ()),
    );
    let lift = |shown| {
        let (kind, name) = (Kind::User, "ana");
        suspensions::reinstate(&w.app, &w.root, Via::Web, kind, name, "fine", shown).map(|_| ())
    };
    changed(lift(shown.as_deref()));
    lift(Some(suspended.reference())).unwrap();
    assert!(matches!(
        put(seen),
        Err(Error::Suspending(Refusal::Changed))
    ));
    assert!(holds().is_none());
}

#[tokio::test]
async fn a_page_of_admin_changes_only_what_it_showed() {
    let w = World::new();
    let root = log_in(&w, "root");
    let path = "/admin/users/ana";
    fn hidden<'a>(html: &'a str, name: &str) -> Vec<&'a str> {
        html.split(&format!("name=\"{name}\" value=\""))
            .skip(1)
            .map(|rest| rest.split('"').next().unwrap())
            .collect()
    }
    let post = async |html: &str, action: &str, until: &str| {
        let form = [
            ("csrf", hidden(html, "csrf")[0]),
            ("shown", hidden(html, "shown")[0]),
            ("action", action),
            ("reason", "zz typed"),
            ("note", "zz noted"),
            ("until", until),
            ("password", PASSWORD),
        ];
        let response = web(&w, &root, "POST", path, &form).await;
        (response.status().as_u16(), text(response).await)
    };
    let holds = || {
        let about = suspensions::about(&w.app, &w.root, Kind::User, "ana").unwrap();
        about.suspension
    };

    let (_, before) = page(&w, &root, path).await;
    assert_eq!(hidden(&before, "shown"), [""]);
    let ban = NewSuspension { ban: true, ..new() };
    let ban = suspensions::suspend(&w.app, &w.root, Via::Cli, Kind::User, "ana", ban).unwrap();
    let ban = ban.suspension;

    let (status, now) = post(&before, "suspend", "2999-12-30").await;
    assert_eq!(status, 409, "{now}");
    assert_eq!(holds().unwrap().id, ban.id);
    assert!(now.contains("Nothing was changed") && now.contains("Banned"));
    for typed in ["zz typed", "zz noted", "2999-12-30"] {
        assert!(now.contains(&format!("value=\"{typed}\"")), "{typed}");
    }
    assert!(!now.contains(PASSWORD));

    // The page that says so shows the ban: whoever sends it again means it.
    assert_eq!(hidden(&now, "shown"), [ban.reference(), ban.reference()]);
    assert_eq!(post(&now, "suspend", "2999-12-30").await.0, 303);
    let suspended = holds().unwrap();
    assert!(!suspended.ban && suspended.until.is_some());

    let (status, now) = post(&now, "reinstate", "").await;
    assert_eq!((status, holds().unwrap().id), (409, suspended.id), "{now}");
    assert_eq!(post(&now, "reinstate", "").await.0, 303);
    assert!(holds().is_none());
}

#[tokio::test]
async fn who_an_agent_answers_to_has_their_own_role() {
    let w = World::new();
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    agent_of(&w, &w.ana, "casa", "helper");
    let root = log_in(&w, "root");
    let answers_to = || {
        let about = suspensions::about(&w.app, &w.root, Kind::Agent, "casa/helper").unwrap();
        assert_eq!(about.workspaces[0].role, Some(Role::Member));
        (about.people[0].subject.name.clone(), about.people[0].role)
    };
    assert_eq!(answers_to(), ("ana".into(), Some(Role::Admin)));
    let path = "/admin/agents/casa/helper";
    let (_, html) = page(&w, &root, path).await;
    assert!(!html.contains("no longer in the workspace"));

    members::set(&w.app, &w.root, "casa", "root", Role::Admin).unwrap();
    members::remove(&w.app, &w.root, "casa", "ana").unwrap();
    assert_eq!(answers_to(), ("ana".into(), None));
    let (_, html) = page(&w, &root, path).await;
    assert!(html.contains("no longer in the workspace"), "{html}");
}

#[tokio::test]
async fn a_refused_call_is_not_a_sign_of_the_agent() {
    for (kind, name) in [
        (Kind::Agent, "casa/quiet"),
        (Kind::User, "ana"),
        (Kind::Workspace, "casa"),
    ] {
        let w = World::new();
        members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
        let (_, token) = agent_of(&w, &w.ana, "casa", "quiet");
        suspend(&w, kind, name);
        let (status, _) = w.api(&token, "GET", "/me", None).await;
        assert_eq!(status, 403, "{name}");
        reinstate(&w, kind, name);

        let page = feedme::page::PageRequest::default();
        let tokens =
            feedme::service::tokens::list(&w.app, &w.root, "casa", "quiet", &page).unwrap();
        assert!(tokens.items[0].last_used_at.is_none(), "{name}");
        let events = events::since(&w.app, &w.root, "casa", 0, 100).unwrap();
        assert!(
            events.iter().all(|event| event.verb != "connected"),
            "{name}"
        );
    }
}

/// Logs in with the form, and returns the status and where it leads.
async fn sign_in(w: &World, username: &str) -> (u16, String) {
    let login = web(w, "", "GET", "/login", &[]).await;
    let cookie = login.headers()[header::SET_COOKIE].to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap().to_owned();
    let page = text(login).await;
    let (_, csrf) = page.split_once("name=\"csrf\" value=\"").unwrap();
    let form = [
        ("csrf", csrf.split('"').next().unwrap()),
        ("username", username),
        ("password", PASSWORD),
        ("next", "/"),
    ];
    let entered = web(w, &cookie, "POST", "/login", &form).await;
    let to = entered.headers().get(header::LOCATION);
    let to = to.map_or("", |to| to.to_str().unwrap()).to_owned();
    (entered.status().as_u16(), to)
}

#[tokio::test]
async fn a_suspended_workspace_keeps_nobody_from_logging_in() {
    let w = World::new();
    suspend(&w, Kind::Workspace, "casa");
    // Ana is only there: she gets in, and is told why there.
    assert_eq!(sign_in(&w, "ana").await, (303, "/".into()));
    let ana = log_in(&w, "ana");
    let (status, told) = page(&w, &ana, "/w/casa/board").await;
    assert_eq!(status, 403);
    assert!(told.contains("Too much &lt;noise&gt;"), "{told}");
    // Root is in another one too, which is still offered.
    assert_eq!(
        sign_in(&w, "root").await,
        (303, "/workspaces?new=true".into())
    );
    let root = log_in(&w, "root");
    let (status, picker) = page(&w, &root, "/workspaces?new=true").await;
    assert_eq!(status, 200, "{picker}");
    assert!(picker.contains("/w/casa/board") && picker.contains("/w/loja/connect"));
}
