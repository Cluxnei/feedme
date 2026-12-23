//! What is counted of who uses the instance, on every surface, and the brake on who uses far too much.

mod common;

use axum::body::Body;
use axum::http::{Request, Response, header};
use common::{PASSWORD, TestAgent, World, text};
use feedme::service::attachments::{self, Owner, Upload};
use feedme::service::board::cards::{self, NewCard};
use feedme::service::suspensions::{self, NewSuspension};
use feedme::service::usage::{self, Flag, Kind, Limits, Row, Window};
use feedme::service::{Actor, Role, audit, auth, codes, workspaces};
use feedme::{App, Config, Error};
use serde_json::json;

fn world(limits: Limits) -> World {
    let w = World::new();
    let mut config = Config::new(w.dir.path().join("test.db"));
    config.limits = limits;
    // The address that a request came from, which these tests set.
    config.trust_proxy = true;
    World {
        app: App::open(config).unwrap(),
        ..w
    }
}

fn report(w: &World, window: Window) -> Vec<Row> {
    usage::flush(&w.app).unwrap();
    usage::report(&w.app, &w.root, window, None).unwrap()
}

fn row(w: &World, kind: Kind, name: &str) -> Row {
    let found = report(w, Window::Hour)
        .into_iter()
        .find(|row| row.kind == kind && row.name == name);
    found.unwrap_or_else(|| panic!("no {name}"))
}

async fn get(w: &World, path: &str, headers: &[(&str, &str)]) -> Response<Body> {
    let mut request = Request::builder()
        .uri(path)
        .header("x-forwarded-for", "10.0.0.7");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    w.send(request.body(Body::empty()).unwrap()).await
}

async fn api(w: &World, token: &str) -> Response<Body> {
    let bearer = format!("Bearer {token}");
    get(w, "/api/v1/me", &[("authorization", &bearer)]).await
}

async fn mcp(w: &World, agent: &TestAgent) -> Response<Body> {
    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header(header::HOST, "feedme.example.com")
        .header(header::AUTHORIZATION, format!("Bearer {}", agent.token))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .body(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })
                .to_string()
                .into(),
        )
        .unwrap();
    w.send(request).await
}

fn retry_after(response: &Response<Body>) -> u64 {
    assert_eq!(response.status(), 429);
    response.headers()[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap()
}

#[tokio::test]
async fn counts_every_surface_and_only_counts() {
    let w = world(Limits::default());
    let agent = w.agent("casa", "bot", Role::Member);
    let cookie = format!(
        "feedme_session={}",
        auth::log_in(&w.app, "ana", PASSWORD, "10.0.0.7").unwrap()
    );
    assert_eq!(api(&w, &agent.token).await.status(), 200);
    assert_eq!(mcp(&w, &agent).await.status(), 200);
    let card = json!({ "title": "zz secret title" });
    assert_eq!(
        w.api(&agent.token, "POST", "/workspaces/casa/cards", Some(card))
            .await
            .0,
        201
    );
    // Reads and refused changes are no writes.
    assert_eq!(
        w.api(
            &agent.token,
            "POST",
            "/workspaces/casa/cards",
            Some(json!({}))
        )
        .await
        .0,
        400
    );
    assert_eq!(
        get(&w, "/w/casa/board", &[("cookie", &cookie)])
            .await
            .status(),
        200
    );
    assert_eq!(api(&w, "nope").await.status(), 401);
    assert_eq!(get(&w, "/api/v1/me", &[]).await.status(), 401);
    assert!(auth::log_in(&w.app, "ana", "a wrong password", "10.0.0.7").is_err());

    let bot = row(&w, Kind::Agent, "casa/bot");
    // Two changes: the card, and that the agent connected, which its first call records.
    assert_eq!(
        (bot.requests, bot.writes, bot.refused, bot.limited),
        (4, 2, 0, 0)
    );
    let casa = row(&w, Kind::Workspace, "casa");
    // The agent's, and the person's page. The agent and its token were made before, by root. The
    // fourth change is the agent's connecting.
    assert_eq!((casa.requests, casa.writes), (5, 4));
    let ana = row(&w, Kind::User, "ana");
    assert_eq!((ana.requests, ana.refused), (1, 1));
    let address = row(&w, Kind::Address, "10.0.0.7");
    assert_eq!((address.requests, address.refused), (2, 3));

    // Added up over the minutes, and nothing in it but counts.
    api(&w, &agent.token).await;
    assert_eq!(row(&w, Kind::Agent, "casa/bot").requests, 5);
    let raw = w.raw();
    let mut statement = raw
        .prepare("SELECT group_concat(kind || id) FROM usage")
        .unwrap();
    let all: String = statement.query_row([], |row| row.get(0)).unwrap();
    assert!(!all.contains("secret") && !all.contains("nope"));
}

#[tokio::test]
async fn an_agent_far_over_its_limit_waits_and_the_others_do_not() {
    let w = world(Limits {
        requests: 5,
        ..Limits::default()
    });
    let (busy, calm) = (
        w.agent("casa", "busy", Role::Member),
        w.agent("casa", "calm", Role::Member),
    );
    for _ in 0..10 {
        assert_eq!(api(&w, &busy.token).await.status(), 200);
    }
    // On every surface, whichever it used until now.
    let refused = api(&w, &busy.token).await;
    assert!((1..=12).contains(&retry_after(&refused)));
    let said = text(refused).await;
    assert!(
        said.contains("rate_limited") && said.contains("wait"),
        "{said}"
    );
    retry_after(&mcp(&w, &busy).await);
    assert_eq!(api(&w, &calm.token).await.status(), 200);

    let row = row(&w, Kind::Agent, "casa/busy");
    assert_eq!(
        (row.limited, row.flags.as_slice()),
        (2, [Flag::Limited].as_slice())
    );
    // First in the list. Nobody was suspended for it.
    assert_eq!(report(&w, Window::Hour)[0].name, "casa/busy");
    assert_eq!(w.count("SELECT count(*) FROM suspensions"), 0);
}

#[tokio::test]
async fn too_many_changes_hold_up_what_comes_next() {
    let w = world(Limits {
        writes: 2,
        workspace_writes: 4,
        ..Limits::default()
    });
    let [one, two, three] = ["one", "two", "three"].map(|name| w.agent("casa", name, Role::Member));
    let elsewhere = w.agent("loja", "bot", Role::Member);
    let write = async |agent: &TestAgent| {
        let card = Some(json!({ "title": "x" }));
        w.api(&agent.token, "POST", "/workspaces/casa/cards", card)
            .await
            .0
            .as_u16()
    };
    // Making the three agents and their tokens was 6 changes in casa, by root, of 8.
    // The other 2 are its card and, with its first call, that it connected.
    assert_eq!(write(&one).await, 201);
    // The workspace has none left, though the agents do.
    assert_eq!([write(&two).await, write(&three).await], [429, 429]);
    assert_eq!(api(&w, &elsewhere.token).await.status(), 200);
    // What agents do does not shut people out.
    let session = auth::log_in(&w.app, "ana", PASSWORD, "x").unwrap();
    let cookie = format!("feedme_session={session}");
    assert_eq!(
        get(&w, "/w/casa/board", &[("cookie", &cookie)])
            .await
            .status(),
        200
    );
    assert!(
        row(&w, Kind::Workspace, "casa")
            .flags
            .contains(&Flag::Limited)
    );
}

#[tokio::test]
async fn an_address_is_held_up_only_for_what_is_not_accepted() {
    let w = world(Limits {
        refused: 3,
        ..Limits::default()
    });
    let agent = w.agent("casa", "bot", Role::Member);
    for _ in 0..6 {
        assert_eq!(api(&w, "nope").await.status(), 401);
    }
    retry_after(&api(&w, "nope").await);
    retry_after(&get(&w, "/api/v1/me", &[]).await);
    let page = get(&w, "/w/casa/board", &[("cookie", "feedme_session=nope")]).await;
    retry_after(&page);
    assert!(text(page).await.contains("Too many requests"));
    // From the same office.
    assert_eq!(api(&w, &agent.token).await.status(), 200);
    let elsewhere = [
        ("authorization", "Bearer nope"),
        ("x-forwarded-for", "10.0.0.8"),
    ];
    assert_eq!(get(&w, "/api/v1/me", &elsewhere).await.status(), 401);
    assert!(row(&w, Kind::Address, "10.0.0.7").limited >= 3);
}

#[tokio::test]
async fn a_browser_that_was_here_before_is_not_held_up_by_its_address() {
    let w = world(Limits {
        refused: 1,
        ..Limits::default()
    });
    let ana = auth::log_in_from(&w.app, "ana", PASSWORD, "10.0.0.7", None).unwrap();
    for _ in 0..4 {
        api(&w, "nope").await;
    }
    let page = async |cookies: String| get(&w, "/w/casa/board", &[("cookie", &cookies)]).await;
    retry_after(&page("feedme_session=over; feedme_device=nope".into()).await);
    // Its session ran out: to the login, like any other day.
    let known = page(format!("feedme_session=over; feedme_device={}", ana.device)).await;
    assert_eq!(known.status(), 303);
    // By itself it opens nothing, and it is no credential of the API.
    let alone = page(format!("feedme_device={}", ana.device)).await;
    assert_eq!(alone.status(), 303);
    let session = page(format!("feedme_session={}", ana.device)).await;
    assert_ne!(session.status(), 200);
}

#[test]
fn logins_that_the_throttle_stops_are_limits_reached() {
    let w = world(Limits::default());
    for _ in 0..7 {
        let _ = auth::log_in(&w.app, "ana", "a wrong password", "10.0.0.9");
    }
    let address = row(&w, Kind::Address, "10.0.0.9");
    assert_eq!((address.refused, address.limited), (7, 2));
    assert_eq!(row(&w, Kind::User, "ana").refused, 5);
}

#[test]
fn what_is_out_of_the_ordinary_is_first() {
    let w = world(Limits::default());
    let hour = "unixepoch() / 3600";
    let add = |kind: &str, id: &str, ago: i64, requests: i64, writes: i64| {
        let sql = format!("INSERT INTO usage SELECT {hour} - ?1, ?2, ?3, ?4, ?5, 0, 0");
        w.raw()
            .execute(&sql, (ago, kind, id, requests, writes))
            .unwrap();
    };
    let ids = [&w.ana, &w.rui, &w.outsider].map(|actor| actor.id().unwrap().to_owned());
    let [ana, rui, outsider] = &ids;
    // As busy every day; ten times as busy today; new, and very busy.
    for day in 1..20 {
        add("user", ana, day * 24, 9_000, 900);
        add("user", rui, day * 24, 1_000, 100);
    }
    add("user", ana, 0, 9_000, 900);
    add("user", rui, 0, 10_000, 1_000);
    add("user", outsider, 0, 30_000, 10);
    let casa: String = w
        .raw()
        .query_row("SELECT id FROM workspaces WHERE slug = 'casa'", [], |row| {
            row.get(0)
        })
        .unwrap();
    add("workspace", &casa, 0, 10, 1);
    for (ago, bytes) in [(48, 1_000_000), (1, 60_000_000)] {
        let sql = format!(
            "INSERT INTO usage_storage (workspace_id, hour, bytes) SELECT ?1, {hour} - ?2, ?3"
        );
        w.raw().execute(&sql, (&casa, ago, bytes)).unwrap();
    }
    let rows = usage::report(&w.app, &w.root, Window::Day, None).unwrap();
    let said: Vec<_> = rows
        .iter()
        .map(|row| (row.name.as_str(), row.flags.clone()))
        .collect();
    assert_eq!(
        said,
        [
            ("rui", vec![Flag::Requests, Flag::Writes]),
            ("outsider", vec![Flag::Requests]),
            ("casa", vec![Flag::Growth]),
            ("ana", vec![]),
        ]
    );
    assert_eq!(
        (rows[2].storage, rows[2].growth),
        (Some(60_000_000), Some(59_000_000))
    );
    let people = usage::report(&w.app, &w.root, Window::Week, Some(Kind::User)).unwrap();
    assert_eq!(people.len(), 3);
}

/// `usage_days` is `usage` added up by day in UTC, through all that is done to it.
#[test]
fn days_are_what_their_hours_add_up_to() {
    let w = world(Limits::default());
    let day = w.count("SELECT unixepoch() / 86400") - 3;
    let add = |hour: i64, requests: i64| {
        let sql =
            "INSERT INTO usage VALUES (?1, 'user', 'a', ?2, 1, 0, 0) ON CONFLICT DO UPDATE SET
                   requests = requests + excluded.requests, writes = writes + excluded.writes";
        w.raw().execute(sql, (hour, requests)).unwrap();
    };
    let days = || {
        let connection = w.raw();
        let kept = "SELECT day, requests, writes FROM usage_days WHERE id = 'a' ORDER BY day";
        let added = "SELECT hour / 24, sum(requests), sum(writes) FROM usage WHERE id = 'a'
                     GROUP BY 1 ORDER BY 1";
        let [kept, added] = [kept, added].map(|sql| {
            let mut statement = connection.prepare(sql).unwrap();
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
            rows.unwrap()
                .map(Result::unwrap)
                .collect::<Vec<(i64, i64, i64)>>()
        });
        assert_eq!(kept, added);
        kept
    };
    // The last hour of a day, and the first ones of the next.
    let midnight = (day + 1) * 24;
    for (hour, requests) in [
        (midnight - 1, 5),
        (midnight, 7),
        (midnight, 1),
        (midnight + 1, 2),
    ] {
        add(hour, requests);
    }
    assert_eq!(days(), [(day, 5, 1), (day + 1, 10, 3)]);
    let forget = |before: i64| {
        let sql = "DELETE FROM usage WHERE hour < ?1";
        w.raw().execute(sql, [before]).unwrap();
        let first = "SELECT coalesce(min(first), 0) FROM usage_days WHERE id = 'a'";
        (days(), w.count(first))
    };
    assert_eq!(forget(midnight), (vec![(day + 1, 10, 3)], midnight));
    assert_eq!(forget(midnight + 1), (vec![(day + 1, 2, 1)], midnight + 1));
    assert_eq!(forget(midnight + 2).0, []);
}

#[test]
fn old_counts_are_forgotten() {
    let w = world(Limits::default());
    let add = |kind: &str, days: i64| {
        let sql =
            "INSERT INTO usage SELECT unixepoch() / 3600 - ?2 * 24 - 1, ?1, ?1 || ?2, 1, 1, 1, 1";
        w.raw().execute(sql, (kind, days)).unwrap();
    };
    for days in [6, 7, 29, 30] {
        add("agent", days);
        add("address", days);
    }
    let _ = auth::log_in(&w.app, "ana", "a wrong password", "x");
    usage::flush(&w.app).unwrap();
    assert_eq!(
        w.count("SELECT count(*) FROM usage WHERE kind = 'agent'"),
        3
    );
    assert_eq!(
        w.count("SELECT count(*) FROM usage WHERE kind = 'address' AND id <> 'x'"),
        1
    );
    // With nothing to add, nothing is written.
    let before = w.count("PRAGMA data_version");
    usage::flush(&w.app).unwrap();
    assert_eq!(w.count("PRAGMA data_version"), before);
}

#[test]
fn measures_what_a_workspace_keeps() {
    let w = world(Limits::default());
    usage::measure(&w.app).unwrap();
    let size = || {
        w.count("SELECT bytes FROM usage_storage JOIN workspaces w ON w.id = workspace_id WHERE slug = 'casa'")
    };
    assert_eq!(size(), 0);
    let new = feedme::service::board::cards::NewCard {
        title: "title".into(),
        description: "é".repeat(500),
        ..Default::default()
    };
    feedme::service::board::cards::create(&w.app, &w.ana, "casa", new).unwrap();
    // Not measured again until something says that it changed.
    usage::measure(&w.app).unwrap();
    assert_eq!(size(), 0);
    usage::flush(&w.app).unwrap();
    usage::measure(&w.app).unwrap();
    assert_eq!(size(), 1005);
    // Files, too.
    let owner = Owner::Card("CAS-1".into());
    let upload = Upload::new("a.txt", vec![b'a'; 300]).unwrap();
    attachments::attach(&w.app, &w.ana, "casa", &owner, &upload).unwrap();
    usage::flush(&w.app).unwrap();
    usage::measure(&w.app).unwrap();
    assert_eq!(size(), 1305);
}

#[test]
fn a_workspace_measured_before_files_were_told_apart_is_measured_again() {
    let w = world(Limits::default());
    usage::measure(&w.app).unwrap();
    w.raw()
        .execute("UPDATE usage_storage SET files = NULL", [])
        .unwrap();
    let unknown = || w.count("SELECT count(*) FROM usage_storage WHERE files IS NULL");
    assert!(unknown() > 0);
    // With nothing written since.
    usage::measure(&w.app).unwrap();
    assert_eq!(unknown(), 0);
}

#[test]
fn only_an_instance_admin_sees_it() {
    let w = world(Limits::default());
    let agent = w.agent("casa", "bot", Role::Admin);
    for actor in [&agent.actor, &w.ana, &w.outsider] {
        let refused = usage::report(&w.app, actor, Window::Day, None);
        assert!(matches!(refused, Err(Error::Forbidden(_))));
    }
    usage::report(&w.app, &Actor::System, Window::Day, None).unwrap();
    // A suspended one is marked.
    workspaces::rename(&w.app, &w.ana, "casa", "x").unwrap_err();
    api_once(&w);
    let new = NewSuspension {
        reason: "x".into(),
        ..Default::default()
    };
    suspensions::suspend(
        &w.app,
        &w.root,
        audit::Via::Web,
        suspensions::Kind::User,
        "ana",
        new,
    )
    .unwrap();
    assert!(row(&w, Kind::User, "ana").suspended);
}

/// Something of ana's to count.
fn api_once(w: &World) {
    let _ = auth::log_in(&w.app, "ana", "a wrong password", "x");
}

#[test]
fn codes_that_do_not_work_are_refused_logins_of_the_address() {
    let w = world(Limits::default());
    for _ in 0..12 {
        assert!(codes::exchange(&w.app, "fdc_nope", "10.0.0.9").is_err());
    }
    let address = row(&w, Kind::Address, "10.0.0.9");
    assert_eq!(
        (address.requests, address.refused, address.limited),
        (0, 12, 2)
    );
}

#[tokio::test]
async fn a_comment_posted_is_one_request() {
    let w = world(Limits::default());
    let new = NewCard {
        title: "Login".into(),
        ..NewCard::default()
    };
    cards::create(&w.app, &w.ana, "casa", new).unwrap();
    let session = auth::log_in(&w.app, "ana", PASSWORD, "x").unwrap();
    let cookie = format!("feedme_session={session}");
    let page = text(get(&w, "/w/casa/cards/CAS-1", &[("cookie", &cookie)]).await).await;
    let csrf = page.split_once("name=\"csrf\" value=\"").unwrap().1;
    let csrf = csrf.split('"').next().unwrap();
    let requests = || row(&w, Kind::User, "ana").requests;
    let fields = |body: &str| {
        let author = w.ana.id().unwrap();
        format!("csrf={csrf}&author={author}&body={body}")
    };
    let multipart: String = [("csrf", csrf), ("body", "second")]
        .iter()
        .map(|(name, value)| {
            format!("--b\r\ncontent-disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
        })
        .chain(["--b--\r\n".to_owned()])
        .collect();
    let forms = [
        ("application/x-www-form-urlencoded", fields("first")),
        ("multipart/form-data; boundary=b", multipart),
    ];
    for (kind, body) in forms {
        let before = requests();
        let request = Request::builder()
            .method("POST")
            .uri("/w/casa/cards/CAS-1")
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, kind)
            .body(body.into())
            .unwrap();
        assert_eq!(w.send(request).await.status(), 303);
        assert_eq!(requests(), before + 1, "{kind}");
    }
}

#[tokio::test]
async fn an_agent_sees_what_is_left_before_it_is_refused() {
    let w = world(Limits {
        requests: 0,
        writes: 5,
        workspace_writes: 20,
        ..Limits::default()
    });
    let bot = w.agent("casa", "bot", Role::Member);
    let other = w.agent("casa", "other", Role::Viewer);
    let spy = w.agent("loja", "spy", Role::Viewer);
    let limits = async |agent: &TestAgent| {
        let (status, limits) = w.api(&agent.token, "GET", "/me/limits", None).await;
        assert_eq!(status, 200);
        limits
    };
    let none = json!({ "per_minute": null, "left": null });
    let card = |n: i32| Some(json!({ "title": format!("Card {n}") }));
    let before = limits(&bot).await;
    assert_eq!(before["own"]["requests"], none);
    assert_eq!(before["own"]["writes"]["per_minute"], 5);
    for n in 0..2 {
        let made = w
            .api(&bot.token, "POST", "/workspaces/casa/cards", card(n))
            .await;
        assert_eq!(made.0, 201);
    }
    let left =
        |limits: &serde_json::Value, of: &str| limits[of]["writes"]["left"].as_i64().unwrap();
    let after = limits(&bot).await;
    assert!(left(&after, "own") < left(&before, "own"), "{after}");
    assert!(left(&after, "workspace") < left(&before, "workspace"));
    // Another agent has its own, and shares the workspace's; another workspace notices nothing.
    let others = limits(&other).await;
    assert!(left(&others, "own") > left(&after, "own"), "{others}");
    assert!(left(&others, "workspace") < left(&before, "workspace"));
    let elsewhere = limits(&spy).await;
    assert!(left(&elsewhere, "workspace") > left(&others, "workspace"));
    assert_eq!(elsewhere["files"]["used"], 0);

    // It is the same count that refuses: whoever is told so had one change left at most.
    for n in 2..20 {
        let last = left(&limits(&bot).await, "own");
        w.api(&bot.token, "POST", "/workspaces/casa/cards", card(n))
            .await;
        if w.api(&bot.token, "GET", "/me", None).await.0 == 429 {
            assert!(last <= 1, "{last}");
            return;
        }
    }
    panic!("never refused");
}

/// Without a clock: nothing comes back to a count that is full, and none was used here before.
#[test]
fn what_one_workspace_uses_is_nothing_to_another() {
    let w = world(Limits::default());
    let left = |actor: &Actor, slug: &str| {
        let of = usage::standing(&w.app, actor, slug).unwrap();
        [of.own.writes.left, of.workspace.writes.left].map(Option::unwrap)
    };
    let full = [600, 3000];
    assert_eq!(left(&w.ana, "casa"), full);
    for _ in 0..400 {
        let new = NewCard {
            title: "Card".into(),
            ..NewCard::default()
        };
        cards::create(&w.app, &w.ana, "casa", new).unwrap();
    }
    let [own, workspace] = left(&w.ana, "casa");
    assert!(own < full[0] && workspace < full[1], "{own} {workspace}");
    assert_eq!(left(&w.root, "loja"), full);
    // The workspace's is shared, and one's own is not.
    let [own, workspace] = left(&w.root, "casa");
    assert!(own == full[0] && workspace < full[1], "{own} {workspace}");
    // Who is not there learns nothing, not even that it is.
    for actor in [&w.ana, &w.outsider] {
        let refused = usage::standing(&w.app, actor, "loja");
        assert!(matches!(refused, Err(Error::NotFound(_))));
    }
}
