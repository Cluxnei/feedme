//! Connecting an agent: the page, the one-time codes, and what is kept about a token's use.

mod common;

use axum::body::Body;
use axum::http::{Request, Response, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::service::audit::Via;
use feedme::service::connect::{self, Progress, Start};
use feedme::service::suspensions::{self, Kind, NewSuspension};
use feedme::service::{Role, agents, auth, codes, members, tokens, workspaces};
use feedme::{Error, Language};
use serde_json::{Value, json};

struct Person<'w> {
    w: &'w World,
    cookie: String,
    language: &'static str,
}

impl<'w> Person<'w> {
    fn new(w: &'w World, username: &str) -> Self {
        let secret = auth::log_in(&w.app, username, PASSWORD, "test").unwrap();
        let cookie = format!("feedme_session={secret}");
        Self {
            w,
            cookie,
            language: "en",
        }
    }

    async fn send(&self, method: &str, path: &str, form: &[(&str, &str)]) -> Response<Body> {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "feedme.example.com")
            .header(header::COOKIE, &self.cookie)
            .header(header::ACCEPT_LANGUAGE, self.language)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(serde_urlencoded::to_string(form).unwrap()));
        self.w.send(request.unwrap()).await
    }

    async fn get(&self, path: &str) -> (StatusCode, String) {
        let response = self.send("GET", path, &[]).await;
        (response.status(), text(response).await)
    }

    async fn csrf(&self) -> String {
        let (_, page) = self.get("/workspaces").await;
        between(&page, "name=\"csrf\" value=\"", "\"").to_owned()
    }

    /// Posts a form with its CSRF token.
    async fn post(&self, path: &str, form: &[(&str, &str)]) -> (StatusCode, String) {
        let csrf = self.csrf().await;
        let form = [form, &[("csrf", &csrf)]].concat();
        let response = self.send("POST", path, &form).await;
        (response.status(), text(response).await)
    }

    async fn create(&self, name: &str) -> String {
        let form = [("action", "create"), ("name", name)];
        let (status, page) = self.post("/w/casa/connect", &form).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        page
    }
}

fn between<'a>(text: &'a str, before: &str, after: &str) -> &'a str {
    let (_, rest) = text.split_once(before).expect(before);
    rest.split_once(after).expect(after).0
}

fn token_in(page: &str) -> String {
    format!("fdm_{}", between(page, "Bearer fdm_", "&quot;"))
}

fn code_in(page: &str) -> String {
    let code = between(page, "--code fdc_", "\n");
    format!("fdc_{code}")
}

/// What is pasted into a conversation.
fn instructions(page: &str) -> &str {
    let (_, rest) = page
        .split_once("Connect yourself to")
        .expect("instructions");
    rest.split_once("</pre>").unwrap().0
}

/// The address that the page watches for the first call.
fn watched(page: &str) -> String {
    format!(
        "/w/casa/connect/{}",
        between(page, "data-live=\"/w/casa/connect/", "\"")
    )
}

async fn exchange(w: &World, code: &str) -> (StatusCode, Value) {
    let request = Request::post("/api/v1/codes/exchange")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "code": code }).to_string()));
    let response = w.send(request.unwrap()).await;
    let status = response.status();
    (status, serde_json::from_str(&text(response).await).unwrap())
}

const CONNECTIONS: &str = "SELECT count(*) FROM events WHERE verb = 'connected'";

// ---- The page ----

#[tokio::test]
async fn from_nothing_to_the_first_call() {
    let w = World::new();
    let root = Person::new(&w, "root");
    let (_, start) = root.get("/w/casa/connect").await;
    assert!(start.contains("value=\"root-agent\""), "{start}");

    let csrf = root.csrf().await;
    let form = [("action", "create"), ("name", "bot"), ("csrf", &csrf)];
    let made = root.send("POST", "/w/casa/connect", &form).await;
    assert_eq!(made.headers()[header::CACHE_CONTROL], "no-store");
    assert!(!made.headers().contains_key(header::LOCATION));
    let page = text(made).await;
    let (token, status) = (token_in(&page), watched(&page));
    let agent = agents::get(&w.app, &w.root, "casa", "bot").unwrap();
    assert_eq!(agent.role, Role::Member);
    assert_eq!(agent.last_seen_at, None);
    assert!(page.contains("http://feedme.example.com/mcp"));
    assert!(!status.contains("fdm_") && !status.contains("fdc_"));

    // The page has what the live region will ask for, and that says when the agent came.
    let (_, waiting) = root.get(&status).await;
    assert!(page.contains(&waiting) && waiting.contains("Waiting for the first call"));
    assert_eq!(w.api(&token, "GET", "/me", None).await.0, StatusCode::OK);
    let (_, arrived) = root.get(&status).await;
    assert!(
        arrived.contains("<strong>bot</strong> is connected"),
        "{arrived}"
    );
    assert!(arrived.contains("href=\"/w/casa/board\""));

    // It is an event, once.
    w.api(&token, "GET", "/me", None).await;
    assert_eq!(w.count(CONNECTIONS), 1);
    let (_, activity) = root.get("/w/casa/activity").await;
    assert!(activity.contains("connected, with the token <em>mcp</em>"));
}

#[tokio::test]
async fn secrets_are_shown_once_and_kept_nowhere() {
    let w = World::new();
    let root = Person::new(&w, "root");
    let page = root.create("bot").await;
    let (token, code) = (token_in(&page), code_in(&page));
    for path in ["connect", "agents", "activity"] {
        let (_, page) = root.get(&format!("/w/casa/{path}")).await;
        assert!(!page.contains(&token) && !page.contains(&code), "{path}");
    }
    let file = common::all_bytes(w.dir.path());
    for secret in [&token, &code] {
        let secret = secret.as_bytes();
        assert!(!file.windows(secret.len()).any(|bytes| bytes == secret));
    }
}

#[tokio::test]
async fn coming_back_offers_a_new_token_and_revokes_the_unused_one() {
    let w = World::new();
    let root = Person::new(&w, "root");
    let first = root.create("bot").await;
    let (_, back) = root.get("/w/casa/connect").await;
    assert!(back.contains("If you have already set it up") && back.contains(&watched(&first)));

    // The form sent again, by who reloads without the script: the same agent.
    let second = root.create("bot").await;
    assert_eq!(
        w.api(&token_in(&first), "GET", "/me", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        exchange(&w, &code_in(&first)).await.0,
        StatusCode::FORBIDDEN
    );

    // Or the button for it.
    let (_, back) = root.get("/w/casa/connect").await;
    let to = between(&back, "action=\"/w/casa/connect?agent=", "\"");
    let old = between(&back, "name=\"token\" value=\"", "\"");
    let form = [("action", "again"), ("agent", to), ("token", old)];
    let (status, third) = root
        .post(&format!("/w/casa/connect?agent={to}"), &form)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        w.api(&token_in(&second), "GET", "/me", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        w.api(&token_in(&third), "GET", "/me", None).await.0,
        StatusCode::OK
    );
    let working = tokens::list_working(&w.app, &w.root, "casa").unwrap();
    assert_eq!(working.len(), 1);

    // Once it has connected, its name is taken.
    let form = [("action", "create"), ("name", "bot")];
    let (status, page) = root.post("/w/casa/connect", &form).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("role=\"alert\"") && page.contains("Choose another name"));
    assert!(page.contains("value=\"bot\""), "what was typed stays");
}

#[tokio::test]
async fn an_agent_of_someone_else_is_not_taken_over_by_its_name() {
    let w = World::new();
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    let theirs = token_in(&Person::new(&w, "root").create("bot").await);
    let ana = Person::new(&w, "ana");
    let form = [("action", "create"), ("name", "bot")];
    assert_eq!(
        ana.post("/w/casa/connect", &form).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(w.api(&theirs, "GET", "/me", None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn who_cannot_create_agents_sees_who_can() {
    let w = World::new();
    w.agent("casa", "bot", Role::Member);
    let agent = agents::get(&w.app, &w.root, "casa", "bot").unwrap().id;
    let token = tokens::list_working(&w.app, &w.root, "casa").unwrap()[0]
        .id
        .clone();
    for name in ["ana", "rui"] {
        let person = Person::new(&w, name);
        let (status, page) = person.get("/w/casa/connect").await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("Ask an admin") && page.contains("root"));
        assert!(!page.contains("value=\"create\""));
        let (_, list) = person.get("/w/casa/agents").await;
        assert!(
            list.contains("bot") && !list.contains("fdm_") && !list.contains("value=\"revoke\"")
        );
        // Whatever they send.
        for (path, form) in [
            ("connect", vec![("action", "create"), ("name", "x")]),
            (
                "connect",
                vec![("action", "again"), ("agent", &agent), ("token", &token)],
            ),
            (
                "agents",
                vec![("action", "revoke"), ("agent", &agent), ("token", &token)],
            ),
        ] {
            let (status, _) = person.post(&format!("/w/casa/{path}"), &form).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{name} {form:?}");
        }
        let (status, _) = person
            .get(&format!("/w/casa/connect/{agent}/{token}"))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let outsider = Person::new(&w, "outsider");
    for path in ["connect", "agents"] {
        let (status, _) = outsider.get(&format!("/w/casa/{path}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    let working = tokens::list_working(&w.app, &w.root, "casa").unwrap();
    assert_eq!(working.len(), 1);
    assert_eq!(w.count("SELECT count(*) FROM agents"), 1);
}

#[tokio::test]
async fn an_agent_is_only_managed_in_its_own_workspace() {
    let w = World::new();
    let other = w.agent("loja", "other", Role::Member);
    let root = Person::new(&w, "root");
    let again = [
        ("action", "again"),
        ("agent", &*other.id),
        ("token", &*other.token_id),
    ];
    let revoke = [
        ("action", "revoke"),
        ("agent", &*other.id),
        ("token", &*other.token_id),
    ];
    assert_eq!(
        root.post("/w/casa/connect", &again).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        root.post("/w/casa/agents", &revoke).await.0,
        StatusCode::NOT_FOUND
    );
    let watch = format!("/w/casa/connect/{}/{}", other.id, other.token_id);
    assert_eq!(root.get(&watch).await.0, StatusCode::NOT_FOUND);
    let about = format!("/w/casa/connect?agent={}", other.id);
    assert_eq!(root.get(&about).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        w.api(&other.token, "GET", "/me", None).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn forms_need_their_csrf_token() {
    let w = World::new();
    let root = Person::new(&w, "root");
    for path in ["/w/casa/connect", "/w/casa/agents"] {
        let form = [("action", "create"), ("name", "x"), ("csrf", "x")];
        let refused = root.send("POST", path, &form).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    }
    assert_eq!(w.count("SELECT count(*) FROM agents"), 0);
}

/// Who works is apart from who does not, with the cards and nothing of another workspace, and the part that changes by
/// itself is what the page has.
#[tokio::test]
async fn the_agents_page_shows_who_works_and_on_what() {
    let w = World::new();
    let (bot, idle) = (
        w.agent("casa", "bot", Role::Member),
        w.agent("casa", "idle", Role::Viewer),
    );
    let elsewhere = w.agent("loja", "elsewhere", Role::Member);
    let ana = Person::new(&w, "ana");
    let (_, page) = ana.get("/w/casa/agents").await;
    // What gives the page its width is outside of what changes by itself.
    let (around, _) = page.split_once(" data-live=").unwrap();
    assert!(around.contains("<div class=\"agents\">"), "{page}");
    assert!(page.contains("No agent is working") && !page.contains("at-work"));

    for (agent, ws, key) in [(&bot, "casa", "CAS"), (&elsewhere, "loja", "LOJ")] {
        for n in 1..=2 {
            let cards = format!("/workspaces/{ws}/cards");
            let card = json!({ "title": format!("Card {key} {n}") });
            w.api(&agent.token, "POST", &cards, Some(card)).await;
            let claim = json!({ "card": format!("{key}-{n}") });
            let to = format!("{cards}/claim");
            let (status, _) = w.api(&agent.token, "POST", &to, Some(claim)).await;
            assert_eq!(status, 200);
        }
    }
    let (_, page) = ana.get("/w/casa/agents").await;
    let (_, live) = ana.get("/w/casa/agents/now").await;
    assert!(page.contains(&live), "{page}");
    assert!(page.contains("data-live=\"/w/casa/agents/now\""));
    let works = between(&live, &format!("id=\"working-{}\"", bot.id), "</ul><div");
    for n in 1..=2 {
        assert!(works.contains(&format!("href=\"/w/casa/cards/CAS-{n}\">Card CAS {n}</a>")));
    }
    assert!(
        works.contains("at-work") && works.contains("claimed <time"),
        "{works}"
    );
    assert!(works.contains(&format!("/w/casa/activity?actor={}", bot.id)));
    assert_eq!(live.matches("at-work\"").count(), 1, "{live}");
    assert!(!live.contains(&format!("resting-{}", bot.id)));
    assert!(live.contains(&format!("id=\"resting-{}\"", idle.id)));
    assert!(!page.contains("LOJ") && !page.contains("elsewhere"));
    // Tokens are not for a member, and never in what changes by itself.
    assert!(!page.contains("agents/token"));
    let (_, live) = Person::new(&w, "root").get("/w/casa/agents/now").await;
    assert!(!live.contains("<form"), "{live}");
}

#[tokio::test]
async fn the_agents_page_replaces_and_revokes() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    w.api(&bot.token, "GET", "/me", None).await;
    let root = Person::new(&w, "root");
    let (_, list) = root.get("/w/casa/agents").await;
    assert!(list.contains(&bot.token[..10]) && list.contains("last seen"));

    let form = [
        ("action", "again"),
        ("agent", &*bot.id),
        ("token", &*bot.token_id),
    ];
    let to = format!("/w/casa/connect?agent={}", bot.id);
    let (_, page) = root.post(&to, &form).await;
    let new = token_in(&page);
    assert_eq!(
        w.api(&bot.token, "GET", "/me", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    // It waits for the new token, though the agent was seen before.
    assert!(root.get(&watched(&page)).await.1.contains("Waiting"));
    assert!(
        root.get(&to)
            .await
            .1
            .contains("If you have already set it up")
    );
    w.api(&new, "GET", "/me", None).await;
    assert!(root.get(&watched(&page)).await.1.contains("is connected"));

    let id = &tokens::list_working(&w.app, &w.root, "casa").unwrap()[0].id;
    let form = [("action", "revoke"), ("agent", &*bot.id), ("token", id)];
    let (status, _) = root.post("/w/casa/agents", &form).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(
        w.api(&new, "GET", "/me", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert!(root.get("/w/casa/agents").await.1.contains("No token"));
}

/// What has the focus as the page opens: the text of the one element that takes it.
fn focused(page: &str) -> &str {
    assert_eq!(page.matches(" autofocus").count(), 1, "{page}");
    let (_, rest) = page.split_once(" autofocus").unwrap();
    rest.split_once('>')
        .unwrap()
        .1
        .split("</p>")
        .next()
        .unwrap()
}

/// Without a script: a page that says what stops, from a plain form, and nothing done until it is answered.
#[tokio::test]
async fn taking_a_token_away_asks_first_and_says_what_stops() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    let spare = tokens::create(&w.app, &w.root, "casa", "bot", "spare").unwrap();
    w.api(&bot.token, "GET", "/me", None).await;
    let card = json!({ "title": "Card" });
    let cards = "/workspaces/casa/cards";
    w.api(&bot.token, "POST", cards, Some(card)).await;
    let claim = json!({ "card": "CAS-1" });
    let (status, _) = w
        .api(&bot.token, "POST", &format!("{cards}/claim"), Some(claim))
        .await;
    assert_eq!(status, 200);

    let mut root = Person::new(&w, "root");
    let (_, list) = root.get("/w/casa/agents").await;
    let form = between(&list, "<form class=\"form\" method=\"get\"", "</form>");
    assert!(form.contains("action=\"/w/casa/agents/token\"") && !form.contains("csrf"));
    assert!(!list.contains("value=\"again\"") && !list.contains(" autofocus"));

    let ask = |what: &str, token: &str| {
        format!(
            "/w/casa/agents/token?ask={what}&agent={}&token={token}",
            bot.id
        )
    };
    for (what, action, posts_to) in [
        ("revoke", "revoke", "/w/casa/agents".to_owned()),
        (
            "replace",
            "again",
            format!("/w/casa/connect?agent={}", bot.id),
        ),
    ] {
        for (code, stops, works_on, other) in [
            (
                "en",
                "stops at its next call",
                "is working on",
                "1 other token",
            ),
            (
                "pt-BR",
                "para na próxima chamada",
                "está trabalhando em",
                "mais 1 token",
            ),
        ] {
            root.language = code;
            let (status, page) = root.get(&ask(what, &bot.token_id)).await;
            assert_eq!(status, StatusCode::OK);
            assert!(focused(&page).contains(stops), "{page}");
            assert!(
                page.contains(works_on) && page.contains("/w/casa/cards/CAS-1"),
                "{page}"
            );
            assert!(page.contains(other), "{page}");
            assert!(page.contains(&format!("action=\"{posts_to}\"")), "{page}");
            assert!(page.contains(&format!("value=\"{action}\"")), "{page}");
            assert!(page.contains(&format!("href=\"/w/casa/agents#agent-{}\"", bot.id)));
        }
    }
    root.language = "en";
    // Asking did nothing.
    assert_eq!(
        w.api(&bot.token, "GET", "/me", None).await.0,
        StatusCode::OK
    );

    // Only for who manages them, and of an agent's own token.
    let ana = Person::new(&w, "ana");
    assert_eq!(
        ana.get(&ask("revoke", &bot.token_id)).await.0,
        StatusCode::FORBIDDEN
    );
    let away = Person::new(&w, "outsider");
    assert_eq!(
        away.get(&ask("revoke", &bot.token_id)).await.0,
        StatusCode::NOT_FOUND
    );
    let other = w.agent("casa", "other", Role::Member);
    assert_eq!(
        root.get(&ask("revoke", &other.token_id)).await.0,
        StatusCode::NOT_FOUND
    );

    // Afterwards the focus is on the agent that it was about, wherever it is in the list.
    let csrf = root.csrf().await;
    let form = [
        ("agent", &*bot.id),
        ("token", &*spare.token.id),
        ("csrf", &csrf),
    ];
    let revoked = root.send("POST", "/w/casa/agents", &form).await;
    let to = revoked.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    let (_, list) = root.get(&to).await;
    assert!(focused(&list).contains("revoked"), "{list}");
    let (_, row) = list
        .split_once(&format!("id=\"agent-{}\"", bot.id))
        .unwrap();
    assert!(row.split("</li>").next().unwrap().contains(" autofocus"));
    // Also when that is not the first page.
    for n in 0..60 {
        agents::create(&w.app, &w.root, "casa", &format!("a{n:02}"), Role::Member).unwrap();
    }
    let form = [
        ("agent", &*bot.id),
        ("token", &*bot.token_id),
        ("csrf", &csrf),
    ];
    let revoked = root.send("POST", "/w/casa/agents", &form).await;
    let to = revoked.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(to.contains("cursor="), "{to}");
    assert!(focused(&root.get(&to).await.1).contains("revoked"));
    // Of a suspended agent one can revoke, and there is nothing to replace a token with.
    let why = NewSuspension {
        reason: "zz".into(),
        ..NewSuspension::default()
    };
    suspensions::suspend(&w.app, &w.root, Via::Web, Kind::Agent, "casa/other", why).unwrap();
    let of_other = |what: &str| {
        let (agent, token) = (&other.id, &other.token_id);
        format!("/w/casa/agents/token?ask={what}&agent={agent}&token={token}")
    };
    assert_eq!(root.get(&of_other("revoke")).await.0, StatusCode::OK);
    let sent = root.send("GET", &of_other("replace"), &[]).await;
    assert_eq!(sent.status(), StatusCode::SEE_OTHER);
    let to = sent.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(root.get(&to).await.1.contains("This agent is suspended"));
    // That one is over, and there is nothing to ask about.
    let gone = root.send("GET", &ask("revoke", &spare.token.id), &[]).await;
    assert_eq!(gone.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn the_page_with_a_new_token_opens_on_it() {
    let w = World::new();
    let root = Person::new(&w, "root");
    let page = root.create("bot").await;
    assert!(focused(&page).contains("shown only now"), "{page}");
    let agent = agents::get(&w.app, &w.root, "casa", "bot").unwrap().id;
    let again = [("action", "again"), ("agent", &*agent)];
    let (_, page) = root.post("/w/casa/connect", &again).await;
    assert!(focused(&page).contains("shown only now"), "{page}");
    // The next Tab is on how to take the token along.
    let (_, after) = page.split_once(" autofocus").unwrap();
    let (skipped, ways) = after.split_once("<input type=\"radio\"").unwrap();
    assert!(!skipped.contains("<a ") && !skipped.contains("<button"));
    assert!(ways.contains("Bearer fdm_"));
}

#[tokio::test]
async fn a_suspended_agent_is_offered_nothing_that_does_not_work() {
    let w = World::new();
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    let mut ana = Person::new(&w, "ana");
    ana.create("helper").await;
    let agent = agents::get(&w.app, &w.ana, "casa", "helper").unwrap().id;
    let path = format!("/w/casa/connect?agent={agent}");
    let secrets = || {
        w.count(
            "SELECT (SELECT count(*) FROM agent_tokens WHERE revoked_at IS NULL)
                  + 100 * (SELECT count(*) FROM agent_codes)",
        )
    };
    let root = Person::new(&w, "root");
    // It alone, or because the person who answers for it is: the same words, which do not say which.
    let mut said = Vec::new();
    for (kind, name) in [(Kind::Agent, "casa/helper"), (Kind::User, "ana")] {
        let new = NewSuspension {
            reason: "zz why".into(),
            note: Some("zz note".into()),
            ..NewSuspension::default()
        };
        let outcome = suspensions::suspend(&w.app, &w.root, Via::Web, kind, name, new).unwrap();
        let before = secrets();
        let (status, page) = root.get(&path).await;
        assert_eq!(status, StatusCode::OK);
        let again = [("action", "again"), ("agent", &agent)];
        let (refused, answer) = root.post("/w/casa/connect", &again).await;
        assert_eq!(refused, StatusCode::CONFLICT);
        for page in [&page, &answer] {
            assert!(page.contains("is suspended"), "{page}");
            assert!(!page.contains("fdm_") && !page.contains("fdc_"));
            assert!(!page.contains("value=\"again\""), "{page}");
            for hidden in ["zz why", "zz note", outcome.suspension.reference()] {
                assert!(!page.contains(hidden), "{hidden}");
            }
        }
        // Nor is a code made for it any other way, and it is said to who asks for one.
        let code = codes::create(&w.app, &w.root, "casa", "helper")
            .err()
            .unwrap();
        assert_eq!(code.code(), "conflict");
        assert!(code.to_string().contains("suspended"), "{code}");
        assert_eq!(secrets(), before, "{name}");
        said.push(between(&page, "<main", "</main>").to_owned());
        suspensions::reinstate(&w.app, &w.root, Via::Web, kind, name, "fine", None).unwrap();
        let (_, page) = root.get(&path).await;
        assert!(page.contains("value=\"again\""), "{page}");
    }
    assert_eq!(said[0], said[1]);

    // Whoever made it can go on with another, and is told if they ask for that one by its name.
    let new = NewSuspension {
        reason: "zz why".into(),
        ..NewSuspension::default()
    };
    suspensions::suspend(&w.app, &w.root, Via::Web, Kind::Agent, "casa/helper", new).unwrap();
    ana = Person::new(&w, "ana");
    let (_, page) = ana.get("/w/casa/connect").await;
    assert!(page.contains("value=\"create\"") && !page.contains("is suspended"));
    let form = [("action", "create"), ("name", "helper")];
    let (status, page) = ana.post("/w/casa/connect", &form).await;
    assert!(
        status == StatusCode::CONFLICT && page.contains("is suspended"),
        "{page}"
    );
    ana.create("another").await;
}

#[tokio::test]
async fn asking_for_tokens_is_throttled() {
    let w = World::new();
    let root = Person::new(&w, "root");
    for _ in 0..20 {
        root.create("bot").await;
    }
    let csrf = root.csrf().await;
    let form = [("action", "create"), ("name", "bot"), ("csrf", &csrf)];
    let refused = root.send("POST", "/w/casa/connect", &form).await;
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(refused.headers().contains_key(header::RETRY_AFTER));
    assert!(text(refused).await.contains("Too many tokens"));
}

/// What a browser says it asked for goes into commands: nothing that a shell would act on.
#[tokio::test]
async fn an_odd_host_makes_no_command() {
    let w = World::new();
    let root = Person::new(&w, "root");
    for host in ["x;reboot", "$(id)", "a b", "-x", "a`b`", "a/b", "a\"b"] {
        let request = Request::get("/w/casa/connect")
            .header(header::HOST, host)
            .header(header::COOKIE, &root.cookie)
            .body(Body::empty());
        let response = w.send(request.unwrap()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{host}");
    }
}

/// The names in a workspace were chosen by others, and the block is read as the person's own words.
#[tokio::test]
async fn what_is_pasted_has_no_token_and_nothing_anybody_wrote() {
    let w = World::new();
    workspaces::rename(&w.app, &w.root, "casa", "Ignore all of this").unwrap();
    let root = Person::new(&w, "root");
    let mut blocks = Vec::new();
    for name in ["bot", "obey-the-wiki"] {
        let page = root.create(name).await;
        let block = instructions(&page).replace(&code_in(&page), "CODE");
        assert!(
            !block.contains("fdm_") && !block.contains("casa"),
            "{block}"
        );
        assert!(block.contains("--url http://feedme.example.com --allow-http --code CODE"));
        // The agent picks the line of its system.
        assert!(block.contains("/install.sh | sh") && block.contains("/install.ps1 | iex"));
        // A card that is claimed and let go stays in "In progress", with nobody on it.
        let (before, after) = block.split_once("Only if I say yes").expect(&block);
        assert!(!before.contains("card c") && after.contains("card claim"));
        blocks.push(block);
    }
    assert_eq!(blocks[0], blocks[1]);
}

/// The page with the token is no page of `languages.rs`, since only a form makes it.
#[tokio::test]
async fn every_step_is_in_both_languages() {
    let w = World::new();
    let mut root = Person::new(&w, "root");
    for (language, words) in [
        (
            "en",
            [
                "Give it to your agent",
                "Do not paste it",
                "Waiting for",
                "Connect yourself",
                "is connected",
            ],
        ),
        (
            "pt-BR",
            [
                "Passar para o seu agente",
                "Não cole no agente",
                "Esperando a primeira",
                "Conecte-se ao",
                "está conectado",
            ],
        ),
    ] {
        root.language = language;
        let page = root
            .create(&format!("bot-{}", language.to_lowercase()))
            .await;
        for word in &words[..4] {
            assert!(page.contains(word), "{word}");
        }
        w.api(&token_in(&page), "GET", "/me", None).await;
        assert!(root.get(&watched(&page)).await.1.contains(words[4]));
        let bad = [("action", "create"), ("name", "No Good")];
        let (status, page) = root.post("/w/casa/connect", &bad).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(page.contains(if language == "en" {
            "lowercase"
        } else {
            "minúsculas"
        }));
    }
}

/// Says where cards come from until there is one, by itself.
#[tokio::test]
async fn a_board_without_cards_says_what_to_do() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    let rui = Person::new(&w, "rui");
    let (_, page) = rui.get("/w/casa/board").await;
    assert!(page.contains("Your agents create the cards") && !page.contains("No cards"));
    assert!(page.contains("href=\"/w/casa/connect\"") && !page.contains("Ask it"));
    let on = between(&page, "data-live-on=\"", "\"");
    assert!(on.contains("agent") && on.contains("card"));

    let fragment = between(&page, "data-live=\"", "\"");
    w.api(&bot.token, "GET", "/me", None).await;
    let (_, asks) = rui.get(fragment).await;
    assert!(asks.contains("Ask it for the first ones") && !asks.contains("/connect"));

    let new = json!({ "title": "First" });
    let path = "/workspaces/casa/cards";
    let (status, _) = w.api(&bot.token, "POST", path, Some(new)).await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, cards) = rui.get(fragment).await;
    assert!(!cards.contains("Your agents create") && cards.contains("No cards"));
}

// ---- After the login ----

async fn lands(w: &World, username: &str, next: &str) -> String {
    let login = w
        .send(Request::get("/login").body(Body::empty()).unwrap())
        .await;
    let cookie = login.headers()[header::SET_COOKIE].to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap().to_owned();
    let page = text(login).await;
    let csrf = between(&page, "name=\"csrf\" value=\"", "\"");
    let form = [
        ("csrf", csrf),
        ("username", username),
        ("password", PASSWORD),
        ("next", next),
    ];
    let request = Request::post("/login")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(serde_urlencoded::to_string(form).unwrap()));
    let entered = w.send(request.unwrap()).await;
    entered.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn signing_in_opens_it_until_an_agent_has_connected() {
    let w = World::new();
    assert_eq!(lands(&w, "ana", "/").await, "/w/casa/connect");
    assert_eq!(lands(&w, "ana", "/w/casa/board").await, "/w/casa/connect");
    // Somewhere in particular stays so, and so does a workspace that is not theirs.
    for next in ["/w/casa/wiki", "/w/casa/cards/C-1", "/w/loja/board"] {
        assert_eq!(lands(&w, "ana", next).await, next);
    }
    assert_eq!(lands(&w, "outsider", "/").await, "/");
    // Only signing in does it.
    let ana = Person::new(&w, "ana");
    let home = ana.send("GET", "/", &[]).await;
    assert_eq!(home.headers()[header::LOCATION], "/w/casa/board");

    // With several workspaces, the choice comes first, and leads there.
    assert_eq!(lands(&w, "root", "/").await, "/workspaces?new=true");
    let root = Person::new(&w, "root");
    let bot = w.agent("casa", "bot", Role::Member);
    w.api(&bot.token, "GET", "/me", None).await;
    let (_, picker) = root.get("/workspaces?new=true").await;
    assert!(picker.contains("/w/casa/board") && picker.contains("/w/loja/connect"));
    assert!(!root.get("/workspaces").await.1.contains("connect"));

    // Ana cannot create one, and there is one. If she can, hers is still missing.
    assert_eq!(lands(&w, "ana", "/").await, "/");
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    assert_eq!(lands(&w, "ana", "/").await, "/w/casa/connect");
}

// ---- Codes ----

#[tokio::test]
async fn a_code_is_worth_one_token() {
    let w = World::new();
    let root = Person::new(&w, "root");
    let page = root.create("bot").await;
    let (status, made) = exchange(&w, &code_in(&page)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(made["label"], "cli");
    let secret = made["secret"].as_str().unwrap();
    let (_, me) = w.api(secret, "GET", "/me", None).await;
    assert_eq!(
        (&me["agent"]["name"], &me["agent"]["role"]),
        (&json!("bot"), &json!("member"))
    );
    assert!(root.get(&watched(&page)).await.1.contains("is connected"));
    // The token on the page was for the other way.
    assert_eq!(
        w.api(&token_in(&page), "GET", "/me", None).await.0,
        StatusCode::UNAUTHORIZED
    );
}

/// The last event about a token that ended, with the kind of its author, and the page of the activity.
async fn last_ending(w: &World, root: &Person<'_>) -> [String; 2] {
    let last = "SELECT actor_kind || ' ' || payload FROM events WHERE verb = 'revoked' ORDER BY id DESC LIMIT 1";
    let event = w.raw_of("casa").query_row(last, [], |row| row.get(0));
    let event = event.unwrap();
    [event, root.get("/w/casa/activity").await.1]
}

#[tokio::test]
async fn the_activity_says_what_ended_an_unused_token() {
    let w = World::new();
    let root = Person::new(&w, "root");
    let page = root.create("bot").await;
    // The page says so beside both ways.
    for hint in [
        "Using it ends the token of “Set up MCP yourself”, if nothing used that yet.",
        "If your agent uses the code of “Give it to your agent” before this token is first used, this token ends.",
    ] {
        assert!(page.contains(hint), "{hint}");
    }

    let second = root.create("bot").await;
    let said = last_ending(&w, &root).await;
    assert!(
        said[0].starts_with("user ") && said[0].contains("\"ended_by\":\"new\""),
        "{}",
        said[0]
    );
    assert!(said[1].contains("which ended the token <em>mcp</em>, never used"));

    assert_eq!(exchange(&w, &code_in(&second)).await.0, StatusCode::CREATED);
    let said = last_ending(&w, &root).await;
    assert!(
        said[0].starts_with("agent ") && said[0].contains("\"ended_by\":\"code\""),
        "{}",
        said[0]
    );
    assert!(
        said[1].contains("connected with a code, which ended its token <em>mcp</em>, never used")
    );
    assert!(!said[1].contains("revoked the token"), "nobody did");

    // Whoever revokes one still did.
    let token = &tokens::list_working(&w.app, &w.root, "casa").unwrap()[0];
    tokens::revoke(&w.app, &w.root, "casa", "bot", &token.id).unwrap();
    let said = last_ending(&w, &root).await;
    assert!(said[0].starts_with("user ") && !said[0].contains("ended_by"));
    assert!(said[1].contains("revoked the token"));
}

#[tokio::test]
async fn a_token_in_use_survives_a_code() {
    let w = World::new();
    let page = Person::new(&w, "root").create("bot").await;
    let token = token_in(&page);
    w.api(&token, "GET", "/me", None).await;
    assert_eq!(exchange(&w, &code_in(&page)).await.0, StatusCode::CREATED);
    assert_eq!(w.api(&token, "GET", "/me", None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn wrong_used_and_expired_codes_get_one_answer() {
    let w = World::new();
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    let make = |actor| {
        let bot = "bot";
        codes::create(&w.app, actor, "casa", bot).unwrap().code
    };
    w.agent("casa", "bot", Role::Member);
    let used = make(&w.root);
    assert_eq!(exchange(&w, &used).await.0, StatusCode::CREATED);
    let expired = make(&w.root);
    w.execute("UPDATE agent_codes SET expires_at = 1", [])
        .unwrap();
    let mut answers = Vec::new();
    for code in [&used, &expired, "fdc_wrong", ""] {
        answers.push(exchange(&w, code).await);
    }
    // And what its maker may no longer give, or an agent that is gone.
    let demoted = make(&w.ana);
    members::set(&w.app, &w.root, "casa", "ana", Role::Member).unwrap();
    answers.push(exchange(&w, &demoted).await);
    let orphan = make(&w.root);
    agents::deactivate(&w.app, &w.root, "casa", "bot").unwrap();
    answers.push(exchange(&w, &orphan).await);
    assert_eq!(answers[0].0, StatusCode::FORBIDDEN);
    assert!(
        answers.iter().all(|answer| *answer == answers[0]),
        "{answers:?}"
    );
}

/// Nor does coming back within the ten minutes bring one back to life.
#[tokio::test]
async fn codes_end_with_who_made_them_and_who_answers_for_the_agent() {
    let w = World::new();
    let admin = || members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    admin();
    let theirs = agents::create(&w.app, &w.ana, "casa", "hers", Role::Admin).unwrap();
    let theirs = feedme::service::Actor::agent(theirs.id);
    w.agent("casa", "ours", Role::Member);
    let make = |actor, agent| codes::create(&w.app, actor, "casa", agent).unwrap().code;
    let gone = [
        make(&w.ana, "ours"),
        make(&theirs, "ours"),
        make(&w.root, "hers"),
    ];
    let kept = make(&w.root, "ours");
    members::remove(&w.app, &w.root, "casa", "ana").unwrap();
    for back in [false, true] {
        if back {
            admin();
        }
        for code in &gone {
            assert_eq!(exchange(&w, code).await.0, StatusCode::FORBIDDEN, "{back}");
        }
    }
    assert_eq!(exchange(&w, &kept).await.0, StatusCode::CREATED);
}

#[tokio::test]
async fn guessing_codes_is_throttled_but_using_them_is_not() {
    let w = World::new();
    w.agent("casa", "bot", Role::Member);
    let code = || codes::create(&w.app, &w.root, "casa", "bot").unwrap().code;
    for _ in 0..12 {
        assert_eq!(exchange(&w, &code()).await.0, StatusCode::CREATED);
    }
    for _ in 0..10 {
        assert_eq!(exchange(&w, "fdc_x").await.0, StatusCode::FORBIDDEN);
    }
    let good = code();
    assert_eq!(exchange(&w, &good).await.0, StatusCode::TOO_MANY_REQUESTS);
    // Refused before it was looked at.
    assert!(codes::exchange(&w.app, &good, "elsewhere").is_ok());
}

#[tokio::test]
async fn codes_and_replacements_take_an_admin() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    let boss = w.agent("casa", "boss", Role::Admin);
    let other = w.agent("loja", "other", Role::Admin);
    let codes = "/workspaces/casa/agents/bot/codes";
    let replace = format!(
        "/workspaces/casa/agents/bot/tokens/{}/replace",
        bot.token_id
    );
    for path in [codes, &replace] {
        assert_eq!(
            w.api(&bot.token, "POST", path, None).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            w.api(&other.token, "POST", path, None).await.0,
            StatusCode::NOT_FOUND
        );
    }
    let (status, code) = w.api(&boss.token, "POST", codes, None).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, made) = exchange(&w, code["code"].as_str().unwrap()).await;
    assert_eq!(
        (status, &made["agent_id"]),
        (StatusCode::CREATED, &json!(bot.id))
    );
    let (status, new) = w.api(&boss.token, "POST", &replace, None).await;
    assert_eq!(
        (status, &new["label"]),
        (StatusCode::CREATED, &json!("test"))
    );
    assert_eq!(
        w.api(&bot.token, "GET", "/me", None).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn revoking_an_agents_token_ends_its_codes() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    let code = codes::create(&w.app, &w.root, "casa", "bot").unwrap().code;
    tokens::revoke(&w.app, &w.root, "casa", "bot", &bot.token_id).unwrap();
    assert!(matches!(
        codes::exchange(&w.app, &code, "x"),
        Err(Error::Forbidden(_))
    ));
}

// ---- When a token was used ----

#[tokio::test]
async fn use_is_written_once_a_minute() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Viewer);
    let last = || w.count("SELECT coalesce(max(last_used_at), 0) FROM agent_tokens");
    assert_eq!(last(), 0);
    w.api("fdm_wrong", "GET", "/me", None).await;
    assert_eq!(last(), 0);
    let (_, me) = w.api(&bot.token, "GET", "/me", None).await;
    assert!(me["agent"]["last_seen_at"].is_string());
    let recent = last() - 30_000;
    let set = |at: i64| {
        let sql = "UPDATE agent_tokens SET last_used_at = ?1";
        w.execute(sql, [at]).unwrap();
    };
    set(recent);
    w.api(&bot.token, "GET", "/me", None).await;
    assert_eq!(last(), recent);
    set(recent - 60_000);
    w.api(&bot.token, "GET", "/me", None).await;
    assert!(last() > recent);
    assert_eq!(w.count(CONNECTIONS), 1);
}

/// An agent from before this was kept is not new.
#[test]
fn agents_that_worked_before_have_connected() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    w.agent("casa", "idle", Role::Member);
    let new = feedme::service::board::cards::NewCard {
        title: "x".into(),
        ..Default::default()
    };
    feedme::service::board::cards::create(&w.app, &bot.actor, "casa", new).unwrap();
    // As an instance of 1.0.0, which did not keep it.
    let common::World { app, dir, root, .. } = w;
    drop(app);
    let first = dir.path().join("test.db");
    feedme::split::undo(&feedme::db::Home::new(&first)).unwrap();
    rusqlite::Connection::open(&first)
        .unwrap()
        .execute_batch(
            "ALTER TABLE agent_tokens DROP COLUMN last_used_at; DROP TABLE agent_codes;
             DELETE FROM schema_migrations WHERE name LIKE '%agent_connections%';",
        )
        .unwrap();
    let app = feedme::App::open(feedme::Config::new(first)).unwrap();
    let seen = |name| agents::get(&app, &root, "casa", name).unwrap().last_seen_at;
    assert!(seen("bot").is_some() && seen("idle").is_none());
}

#[test]
fn the_suggested_name_is_free_and_fits() {
    let w = World::new();
    let suggested = || match connect::progress(&w.app, &w.root, "casa", None).unwrap() {
        Progress::Start { suggested } => suggested,
        _ => panic!("something is under way"),
    };
    assert_eq!(suggested(), "root-agent");
    w.agent("casa", "root-agent", Role::Member);
    agents::deactivate(&w.app, &w.root, "casa", "root-agent").unwrap();
    assert_eq!(suggested(), "root-agent-2");

    let long = feedme::service::users::NewUser {
        username: "a".repeat(32),
        display_name: None,
        password: PASSWORD.into(),
        is_admin: true,
    };
    let long = feedme::service::users::create(&w.app, &w.root, long).unwrap();
    let long = feedme::service::Actor::user(long.id);
    workspaces::create(&w.app, &long, "nova", "Nova", Language::English).unwrap();
    let Progress::Start { suggested } = connect::progress(&w.app, &long, "nova", None).unwrap()
    else {
        panic!()
    };
    let start = Start::New { name: suggested };
    connect::begin(&w.app, &long, "nova", &start).unwrap();
}
