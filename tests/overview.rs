//! What is counted of how agents use the instance, what never is, and what its admins see of it.

mod common;

use std::time::Instant;

use axum::body::Body;
use axum::http::{Request, Response, header};
use common::{PASSWORD, TestAgent, World, text};
use feedme::operation::{AGAIN_HEADER, COMMAND_HEADER};
use feedme::service::overview::{self, Attention, Report, Whose};
use feedme::service::{Actor, Role, auth, usage};
use feedme::{App, Config, Error};
use serde_json::{Value, json};

const ROOM: u64 = 1024 * 1024 * 1024;

fn report(w: &World, days: i64) -> Report {
    usage::flush(&w.app).unwrap();
    overview::flush(&w.app).unwrap();
    overview::tally(&w.app, || true).unwrap();
    overview::tidy(&w.app).unwrap();
    overview::report(&w.app, &w.root, days, ROOM).unwrap()
}

/// The same database, as after a restart.
fn again(w: World, change: impl FnOnce(&mut Config)) -> World {
    let mut config = Config::new(w.dir.path().join("test.db"));
    change(&mut config);
    let app = App::open(config).unwrap();
    World { app, ..w }
}

async fn mcp(w: &World, token: &str, method: &str, params: Value) -> Response<Body> {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header(header::HOST, "feedme.example.com")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .body(Body::from(body.to_string()));
    w.send(request.unwrap()).await
}

async fn opens(w: &World, agent: &TestAgent, client: &str, version: &str) {
    let params = json!({
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": { "name": client, "version": version },
    });
    let answer = mcp(w, &agent.token, "initialize", params).await;
    assert_eq!(answer.status(), 200);
}

async fn call(w: &World, agent: &TestAgent, tool: &str, arguments: Value) -> String {
    let params = json!({ "name": tool, "arguments": arguments });
    text(mcp(w, &agent.token, "tools/call", params).await).await
}

async fn command(w: &World, token: &str, path: &str, headers: &[(&str, &str)]) -> u16 {
    let mut request = Request::builder()
        .uri(format!("/api/v1{path}"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let answer = w.send(request.body(Body::empty()).unwrap()).await;
    answer.status().as_u16()
}

/// Everything in the tables of the counts, one line a row.
fn everything(w: &World) -> String {
    let db = w.raw();
    let mut tables = db
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name LIKE 'overview%'")
        .unwrap();
    let tables: Vec<String> = tables
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(tables.len(), 8);
    let mut all = String::new();
    for table in tables {
        let mut rows = db.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = rows.column_count();
        let mut rows = rows.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            all += &table;
            for at in 0..columns {
                all += &format!(" {:?}", row.get_ref(at).unwrap());
            }
            all.push('\n');
        }
    }
    all
}

/// `Text([122, 122])` for `zz`.
fn as_bytes(text: &str) -> String {
    let bytes: Vec<String> = text.bytes().map(|byte| byte.to_string()).collect();
    bytes.join(", ")
}

#[tokio::test]
async fn nothing_that_is_sent_reaches_the_counts() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    const SECRET: &str = "zzsecretzz";
    opens(&w, &bot, "claude-code", "2.1.0").await;
    let card = json!({ "title": SECRET, "description": SECRET, "labels": [SECRET] });
    call(&w, &bot, "create_card", card).await;
    for (tool, arguments) in [
        ("search", json!({ "query": SECRET })),
        ("get_card", json!({ "card": SECRET })),
        ("update_claim", json!({ "card": SECRET, "action": SECRET })),
        ("claim_card", json!({ "card": SECRET, SECRET: SECRET })),
        ("read_page", json!({ "page": SECRET })),
        ("create_page", json!({ "title": SECRET, "body": SECRET })),
        ("attach_file", json!({ "card": "CAS-1", "file": SECRET })),
        ("report", json!({ "reason": SECRET, "card": SECRET })),
        (SECRET, json!({})),
    ] {
        call(&w, &bot, tool, arguments).await;
    }
    for path in [
        format!("/workspaces/{SECRET}"),
        format!("/workspaces/casa/cards/{SECRET}"),
        format!("/workspaces/casa/cards?label={SECRET}"),
        format!("/workspaces/casa/cards?limit={SECRET}"),
        format!("/workspaces/casa/search?q={SECRET}"),
        format!("/{SECRET}"),
    ] {
        let said = format!("card list {SECRET}");
        for headers in [
            &[(COMMAND_HEADER, SECRET), ("user-agent", SECRET)][..],
            &[(COMMAND_HEADER, said.as_str()), (AGAIN_HEADER, SECRET)],
            &[(COMMAND_HEADER, "card list"), ("x-forwarded-for", SECRET)],
        ] {
            command(&w, &bot.token, &path, headers).await;
        }
    }
    command(&w, SECRET, "/me", &[]).await;
    let r = report(&w, 7);
    assert!(r.operations.len() > 10, "{:?}", r.operations);
    assert!(r.refusals.len() > 5);

    let all = everything(&w);
    assert!(all.contains(&as_bytes("claude-code")), "the search works");
    assert!(!all.contains(&as_bytes(SECRET)), "{all}");
    assert!(!all.contains(&as_bytes("10.0.")), "an address");
    assert!(!serde_json::to_string(&r).unwrap().contains(SECRET));
}

#[tokio::test]
async fn calls_are_counted_with_how_they_ended_and_who_made_them() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    opens(&w, &bot, "claude-code", "2.1.0").await;
    call(&w, &bot, "create_card", json!({ "title": "one" })).await;
    let card = json!({ "card": "CAS-1" });
    call(&w, &bot, "claim_card", card.clone()).await;
    let done = json!({ "card": "CAS-1", "action": "complete" });
    call(&w, &bot, "update_claim", done.clone()).await;
    // Both ways of saying no: to what is asked, and to how.
    call(&w, &bot, "get_card", json!({ "card": "CAS-9" })).await;
    call(&w, &bot, "get_card", json!({ "nothing": true })).await;
    overview::flush(&w.app).unwrap();

    // A restart: the agent does not open MCP again.
    let w = again(w, |_| {});
    let answer = call(&w, &bot, "get_card", card).await;
    let r = report(&w, 7);
    let of = |name: &str| {
        r.operations
            .iter()
            .find(|row| row.operation == name)
            .unwrap()
    };
    assert_eq!(of("update_claim:complete").calls.now, 1);
    let get = of("get_card");
    assert_eq!((get.calls.now, get.refused.now, get.failed.now), (3, 2, 0));
    assert!(get.half_under.is_some());
    assert!(get.largest.unwrap() > 50 && get.largest.unwrap() < answer.len() as i64);
    let reasons: Vec<_> = r.refusals.iter().map(|row| row.reason.as_str()).collect();
    assert_eq!(reasons, ["bad_request", "not_found:card"]);
    assert_eq!(r.refusals[0].agents, Some(1));
    let [client] = &r.clients[..] else {
        panic!("{:?}", r.clients)
    };
    assert_eq!(
        (client.client.as_str(), client.version.as_str()),
        ("claude-code", "2.1.0")
    );
    assert_eq!((client.calls, client.agents), (6, Some(1)));

    let [casa] = &r.work[..] else {
        panic!("{:?}", r.work)
    };
    assert_eq!(casa.workspace, "casa");
    assert_eq!(
        (casa.created.now, casa.claimed.now, casa.completed.now),
        (1, 1, 1)
    );
    assert_eq!(
        (casa.done_from_a_claim, casa.half_done_under),
        (1, Some(15))
    );
    let steps = &r.steps;
    for step in [
        steps.created,
        steps.connected,
        steps.claimed,
        steps.completed,
    ] {
        assert_eq!(step.now, 1);
    }
    let agents = r.active.iter().find(|row| row.kind == "agents").unwrap();
    assert_eq!((agents.today, agents.week.now, agents.new.now), (1, 1, 1));
    // All is well with an instance this small, whatever was refused.
    assert_eq!(r.attention, []);
}

#[tokio::test]
async fn a_command_counts_once_and_an_old_one_by_its_route() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    let new = [
        (COMMAND_HEADER, "card list"),
        ("user-agent", "feedme-cli/99.0.0"),
    ];
    let more = [new[0], new[1], (AGAIN_HEADER, "1")];
    command(&w, &bot.token, "/me", &new).await;
    command(&w, &bot.token, "/workspaces/casa/cards", &more).await;
    command(&w, &bot.token, "/workspaces/casa/cards", &more).await;
    // It went wrong later on.
    command(&w, &bot.token, "/workspaces/casa/cards?column=nope", &more).await;
    let old = w.agent("casa", "old", Role::Member);
    command(&w, &old.token, "/me", &[("user-agent", "feedme-cli/1.0.0")]).await;
    command(&w, &old.token, "/me", &[("user-agent", "curl/8")]).await;
    command(&w, "wrong", "/me", &[]).await;

    let r = report(&w, 7);
    let of = |name: &str| {
        r.operations
            .iter()
            .find(|row| row.operation == name)
            .unwrap()
    };
    let list = of("card list");
    assert_eq!(
        (list.calls.now, list.refused.now),
        (2, 1),
        "{:?}",
        r.refusals
    );
    let me = of("GET /api/v1/me");
    assert_eq!((me.calls.now, me.refused.now), (3, 1));
    let clients: Vec<_> = r
        .clients
        .iter()
        .map(|c| (c.client.as_str(), c.version.as_str()))
        .collect();
    assert!(
        !clients.iter().any(|(name, _)| name.contains("curl")),
        "{clients:?}"
    );
    // Nobody knows whose these are, which is not that they are no one's.
    let silent = r.clients.iter().find(|c| c.client.is_empty()).unwrap();
    assert_eq!((silent.calls, silent.agents), (2, None));
    let refused = r
        .refusals
        .iter()
        .find(|row| row.reason == "unauthenticated");
    assert_eq!(refused.unwrap().agents, None);
    let [old] = &r.old_command_lines[..] else {
        panic!("{:?}", r.old_command_lines)
    };
    assert_eq!(
        (old.agent.as_str(), old.version.as_str()),
        ("casa/old", "1.0.0")
    );
    // Of a tool with actions, only those.
    let unused: Vec<_> = r.unused.iter().map(|row| row.operation).collect();
    assert!(unused.contains(&"card claim") && !unused.contains(&"card list"));
    assert!(unused.contains(&"update_claim:complete") && !unused.contains(&"update_claim"));
}

#[tokio::test]
async fn made_up_clients_are_bounded() {
    let w = World::new();
    let first = w.agent("casa", "first", Role::Member);
    let nasty = "<script>\u{202e}\n'; DROP TABLE x; -- ".repeat(40);
    opens(&w, &first, &nasty, &nasty).await;
    call(&w, &first, "overview", json!({})).await;
    overview::flush(&w.app).unwrap();
    let (name, version): (String, String) = w
        .raw()
        .query_row("SELECT client, version FROM overview_calls", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert!(name.len() <= 40 && version.len() <= 20, "{name} {version}");
    let fine = |c: char| c.is_ascii_alphanumeric() || " ._+/-".contains(c);
    assert!(name.chars().chain(version.chars()).all(fine), "{name}");

    // One agent cannot use them all up, and many together only as many as there are.
    for turn in 0..30 {
        opens(&w, &first, &format!("made up {turn}"), "1").await;
        call(&w, &first, "overview", json!({})).await;
    }
    overview::flush(&w.app).unwrap();
    let clients = "SELECT count(DISTINCT client || version) FROM overview_calls";
    assert!(w.count(clients) <= 6, "five of its own, and other");
    assert_eq!(w.count("SELECT count(*) FROM overview_agent_clients"), 5);
    assert_eq!(w.count("SELECT sum(calls) FROM overview_calls"), 31);
    for agent in 0..25 {
        let agent = w.agent("casa", &format!("bot-{agent}"), Role::Member);
        for turn in 0..5 {
            opens(&w, &agent, &format!("{} {turn}", agent.id), "1").await;
            call(&w, &agent, "overview", json!({})).await;
        }
        overview::flush(&w.app).unwrap();
    }
    // A hundred, and "other". Restarting does not make more room.
    assert_eq!(w.count(clients), 101);
    let w = again(w, |_| {});
    let last = w.agent("casa", "last", Role::Member);
    opens(&w, &last, "one more", "1").await;
    call(&w, &last, "overview", json!({})).await;
    overview::flush(&w.app).unwrap();
    assert_eq!(w.count(clients), 101);
    assert_eq!(w.count("SELECT sum(calls) FROM overview_calls"), 157);
    let r = overview::report(&w.app, &w.root, 7, ROOM).unwrap();
    assert!(r.clients.len() <= 50);
}

#[tokio::test]
async fn an_hour_adds_only_so_many_rows() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    opens(&w, &bot, "claude-code", "2.1.0").await;
    let fill = |from: i64, to: i64| {
        let sql = format!(
            "WITH RECURSIVE n(i) AS (SELECT {from} UNION ALL SELECT i + 1 FROM n WHERE i < {to})
             INSERT INTO overview_calls
             SELECT unixepoch() / 3600 + later.value, 'mcp', 'zz', 'zz', i, 'done', '', 1, 0, 0
             FROM n, json_each('[0, 1]') later"
        );
        w.raw().execute_batch(&sql).unwrap();
    };
    fill(1, 500);
    call(&w, &bot, "overview", json!({})).await;
    overview::flush(&w.app).unwrap();
    let real = "SELECT count(*) FROM overview_calls WHERE operation <> 'zz'";
    assert_eq!(w.count(real), 1);
    assert_eq!(w.count(&format!("{real} AND client = 'other'")), 1);
    fill(501, 1000);
    call(&w, &bot, "overview", json!({})).await;
    call(&w, &bot, "list_cards", json!({})).await;
    overview::flush(&w.app).unwrap();
    assert_eq!(w.count(real), 1, "nothing new");
    let calls = "SELECT sum(calls) FROM overview_calls WHERE operation = 'overview'";
    assert_eq!(w.count(calls), 2, "and what was there goes on");

    let sql = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20)
         INSERT INTO overview_agent_refusals
         SELECT unixepoch() / 3600 + later.value, ?1, 'w', 'mcp', 'zz', i, 1
         FROM n, json_each('[0, 1]') later";
    w.raw().execute(sql, [&bot.id]).unwrap();
    let other = w.agent("casa", "other", Role::Member);
    for agent in [&bot, &other] {
        call(&w, agent, "get_card", json!({ "card": "CAS-9" })).await;
    }
    overview::flush(&w.app).unwrap();
    let new = "SELECT count(*) FROM overview_agent_refusals WHERE operation <> 'zz'";
    assert_eq!(w.count(new), 1, "of the one that had few");
}

#[tokio::test]
async fn an_agent_that_repeats_what_is_refused_needs_attention() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    for _ in 0..19 {
        call(&w, &bot, "get_card", json!({ "card": "CAS-9" })).await;
    }
    assert_eq!(report(&w, 1).attention, []);
    call(&w, &bot, "get_card", json!({ "card": "CAS-9" })).await;
    let r = report(&w, 1);
    let looping = r.attention.iter().any(|found| {
        matches!(found, Attention::Looping { agent, operation, reason, calls: 20, .. }
            if agent == "casa/bot" && operation == "get_card" && reason == "not_found:card")
    });
    assert!(looping, "{:?}", r.attention);

    // Nearly no room for files, and errors of ours.
    let hour = "unixepoch() / 3600";
    w.raw()
        .execute_batch(&format!(
            "INSERT INTO usage_storage (workspace_id, hour, bytes, files)
                 SELECT id, {hour}, 950, 900 FROM workspaces WHERE slug = 'loja';
             INSERT INTO overview_calls VALUES
                 ({hour}, 'mcp', 'search', '', '', 'failed', 'internal', 5, 0, 0);"
        ))
        .unwrap();
    let r = overview::report(&w.app, &w.root, 1, 1000).unwrap();
    assert!(
        matches!(&r.attention[0], Attention::Failing { operation, .. } if operation == "search"),
        "ours first: {:?}",
        r.attention
    );
    let full = r.attention.iter().any(|found| {
        matches!(found, Attention::NearlyFull { workspace, percent: 90, .. } if workspace == "loja")
    });
    assert!(full, "{:?}", r.attention);
}

#[tokio::test]
async fn a_long_history_is_counted_in_steps_and_once() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    let casa: String = w
        .raw()
        .query_row("SELECT id FROM workspaces WHERE slug = 'casa'", [], |row| {
            row.get(0)
        })
        .unwrap();
    // Whom its file knows by now.
    let known = "INSERT OR IGNORE INTO actors (id, kind, name) VALUES (?1, 'agent', 'bot')";
    w.raw_of("casa").execute(known, [&bot.id]).unwrap();
    // 700 cards claimed at some hour of the last 40 days, and done two hours later.
    w.raw_of("casa")
        .execute(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 699)
             INSERT INTO events (project_id, actor_kind, actor_id, verb, subject_type, subject_id, payload, created_at)
             SELECT ?1, 'agent', ?2, v.verb, 'card', 'card-' || i, '{}',
                    (unixepoch() - 40 * 86400 + i * 4500 + v.later) * 1000
             FROM n, (SELECT 'claimed' AS verb, 0 AS later UNION ALL SELECT 'completed', 7200) v
             ORDER BY i, later",
            (&casa, &bot.id),
        )
        .unwrap();
    overview::tally(&w.app, || false).unwrap();
    let done = "SELECT coalesce(sum(cards), 0) FROM overview_work WHERE what = 'completed'";
    let halfway = w.count(done);
    assert!(halfway > 0 && halfway < 700, "{halfway}");
    let r = overview::report(&w.app, &w.root, 30, ROOM).unwrap();
    assert_eq!(r.to_count, 1, "casa's rest, and not the few of loja");
    overview::tally(&w.app, || true).unwrap();
    overview::tally(&w.app, || true).unwrap();
    assert_eq!(w.count(done), 700);
    let r = overview::report(&w.app, &w.root, 30, ROOM).unwrap();
    assert_eq!(r.to_count, 0);
    let casa = r.work.iter().find(|row| row.workspace == "casa").unwrap();
    assert_eq!(casa.half_done_under, Some(240));
    assert!(casa.completed.before.unwrap() > 0);
}

#[tokio::test]
async fn old_hours_are_added_up_and_older_ones_deleted() {
    let w = World::new();
    w.raw()
        .execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 599)
             INSERT INTO overview_calls
             SELECT (unixepoch() / 86400 - 40) * 24 + i % 24, 'mcp', 'overview', 'made up ' || i, '1', 'done', '',
                    i + 1, 10, i FROM n;
             INSERT INTO overview_times SELECT DISTINCT hour, 'mcp', 'overview', 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2
                 FROM overview_calls;
             INSERT INTO overview_times SELECT 24, 'mcp', 'overview', 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2;
             INSERT INTO overview_agent_refusals VALUES (24, 'a', 'w', 'mcp', 'overview', 'forbidden', 1);",
        )
        .unwrap();
    overview::tidy(&w.app).unwrap();
    assert_eq!(
        w.count("SELECT count(DISTINCT hour) FROM overview_calls"),
        1
    );
    assert_eq!(
        w.count("SELECT sum(calls) FROM overview_calls"),
        600 * 601 / 2
    );
    assert_eq!(
        w.count("SELECT count(*) FROM overview_calls"),
        501,
        "the least of them are other"
    );
    assert_eq!(w.count("SELECT max(largest) FROM overview_calls"), 599);
    assert_eq!(w.count("SELECT count(*) FROM overview_times"), 1);
    assert_eq!(w.count("SELECT under_2 + longer FROM overview_times"), 72);
    assert_eq!(w.count("SELECT count(*) FROM overview_agent_refusals"), 0);
}

#[tokio::test]
async fn what_is_turned_off_counts_nothing() {
    let w = again(World::new(), |config| config.overview = false);
    let bot = w.agent("casa", "bot", Role::Member);
    opens(&w, &bot, "claude-code", "2.1.0").await;
    call(&w, &bot, "overview", json!({})).await;
    command(&w, &bot.token, "/nothing", &[]).await;
    let r = report(&w, 7);
    assert!(!r.counting && r.operations.is_empty() && r.work.is_empty());
    assert_eq!(everything(&w), "");
    // The brake goes on, and so do its counts.
    usage::flush(&w.app).unwrap();
    assert!(w.count("SELECT count(*) FROM usage") > 0);
}

#[test]
fn what_is_slow_is_listed_however_seldom_it_is_used() {
    let w = World::new();
    // Thirty busy and quick ones, and one that was called once and took seconds.
    w.raw()
        .execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 30)
             INSERT INTO overview_calls
             SELECT unixepoch() / 3600, 'mcp', 'quick ' || i, '', '', 'done', '', 100, 0, 0 FROM n;
             INSERT INTO overview_calls VALUES
                 (unixepoch() / 3600, 'mcp', 'slow', '', '', 'done', '', 1, 0, 0);
             INSERT INTO overview_times
             SELECT hour, surface, operation, iif(operation = 'slow', 0, 100),
                    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, iif(operation = 'slow', 1, 0), 0 FROM overview_calls;",
        )
        .unwrap();
    let r = overview::report(&w.app, &w.root, 7, ROOM).unwrap();
    assert_eq!(r.operations.last().unwrap().operation, "slow");
    let slowest = r.slowest();
    assert_eq!(slowest[0].operation, "slow");
    assert_eq!((slowest[0].most_under, slowest.len()), (Some(5000), 10));
}

/// Another process than the server, which only knows what it is told.
#[test]
fn the_command_says_whether_the_server_counts() {
    let w = World::new();
    let run = |counting: Option<&str>, json: bool| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_feedme"));
        command
            .args(["admin", "--db"])
            .arg(w.dir.path().join("test.db"));
        command.arg("overview").env_remove("FEEDME_OVERVIEW");
        command.args(json.then_some("--json"));
        command.envs(counting.map(|counting| ("FEEDME_OVERVIEW", counting)));
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let off = "counts nothing any more";
    assert!(run(Some("false"), false).contains(off));
    assert!(!run(None, false).contains(off));
    for (counting, is) in [(Some("false"), false), (Some("true"), true), (None, true)] {
        let report: Value = serde_json::from_str(&run(counting, true)).unwrap();
        assert_eq!(report["counting"], is);
    }
}

#[tokio::test]
async fn whoever_is_deleted_leaves_no_count_behind() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    let other = w.agent("loja", "other", Role::Member);
    for agent in [&bot, &other] {
        opens(&w, agent, "claude-code", "2.1.0").await;
        call(&w, agent, "get_card", json!({ "card": "X-9" })).await;
    }
    report(&w, 7);
    assert!(everything(&w).contains(&as_bytes(&bot.id)));
    overview::forget(&w.raw(), Whose::Agent(&bot.id)).unwrap();
    assert!(!everything(&w).contains(&as_bytes(&bot.id)));
    let loja = w
        .raw()
        .query_row("SELECT id FROM workspaces WHERE slug = 'loja'", [], |row| {
            row.get::<_, String>(0)
        });
    let loja = loja.unwrap();
    assert!(everything(&w).contains(&as_bytes(&loja)));
    overview::forget(&w.raw(), Whose::Workspace(&loja)).unwrap();
    let all = everything(&w);
    assert!(!all.contains(&as_bytes(&loja)) && !all.contains(&as_bytes(&other.id)));
}

/// The jobs that count come every ten minutes: until then, a new instance would show nobody.
#[tokio::test]
async fn the_page_counts_who_was_here_until_now() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    assert_eq!(command(&w, &bot.token, "/me", &[]).await, 200);
    let session = auth::log_in(&w.app, "root", PASSWORD, "test").unwrap();
    for _ in 0..2 {
        let request = Request::get("/admin/overview")
            .header(header::COOKIE, format!("feedme_session={session}"))
            .body(Body::empty());
        assert_eq!(w.send(request.unwrap()).await.status(), 200);
    }
    let seen = overview::report(&w.app, &w.root, 7, ROOM).unwrap();
    let today = |kind| {
        let row = seen.active.iter().find(|row| row.kind == kind);
        row.map(|row| row.today)
    };
    assert_eq!((today("agents"), today("users")), (Some(1), Some(1)));
}

#[test]
fn only_the_instances_admins_see_it() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Admin);
    for actor in [&w.ana, &w.rui, &w.outsider, &bot.actor] {
        let refused = overview::report(&w.app, actor, 7, ROOM);
        assert!(matches!(refused, Err(Error::Forbidden(_))), "{refused:?}");
    }
    overview::report(&w.app, &Actor::System, 7, ROOM).unwrap();
    for days in [0, -1, 201, i64::MAX] {
        let wrong = overview::report(&w.app, &w.root, days, ROOM);
        assert!(matches!(wrong, Err(Error::Invalid { field: "days", .. })));
    }
}

/// What counting costs a request. `cargo test --release --test overview -- --ignored --nocapture`
#[tokio::test]
#[ignore = "measures"]
async fn cost_of_counting() {
    let mut worlds = Vec::new();
    for overview in [true, false] {
        let w = again(World::new(), |config| {
            config.overview = overview;
            // The brake is not what is measured.
            config.limits.requests = 0;
            config.limits.workspace_requests = 0;
        });
        let bot = w.agent("casa", "bot", Role::Member);
        worlds.push((w, bot, Vec::new()));
    }
    // Turn about, so that whatever else the machine does falls on both.
    for _ in 0..3000 {
        for (w, bot, times) in &mut worlds {
            let begun = Instant::now();
            command(w, &bot.token, "/me", &[(COMMAND_HEADER, "whoami")]).await;
            times.push(begun.elapsed());
        }
    }
    for ((_, _, times), name) in worlds.iter_mut().zip(["counting", "not counting"]) {
        times.sort();
        let at = |part: usize| times[times.len() * part / 100];
        println!("{name}: half under {:?}, 95% under {:?}", at(50), at(95));
    }
    let begun = Instant::now();
    overview::flush(&worlds[0].0.app).unwrap();
    println!("flush: {:?}", begun.elapsed());
}
