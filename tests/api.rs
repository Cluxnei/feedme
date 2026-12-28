mod common;

use axum::http::StatusCode;
use common::World;
use feedme::service::Role;
use serde_json::{Value, json};

#[tokio::test]
async fn an_admin_agent_manages_its_workspace() {
    let w = World::new();
    let boss = w.agent("casa", "boss", Role::Admin);
    let t = &boss.token;

    let (status, me) = w.api(t, "GET", "/me", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&me["agent"]["name"], &me["workspace"]),
        (&json!("boss"), &json!("casa"))
    );

    let agents = "/workspaces/casa/agents";
    let body = json!({ "name": "worker", "role": "member" });
    let (status, worker) = w.api(t, "POST", agents, Some(body.clone())).await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(worker["created_at"].as_str().unwrap().ends_with('Z'));
    let (status, error) = w.api(t, "POST", agents, Some(body)).await;
    assert_eq!(
        (status, &error["error"]["code"]),
        (StatusCode::CONFLICT, &json!("conflict"))
    );

    let worker = format!("{agents}/worker");
    let body = Some(json!({ "label": "laptop" }));
    let (status, token) = w.api(t, "POST", &format!("{worker}/tokens"), body).await;
    assert_eq!(status, StatusCode::CREATED);
    let secret = token["secret"].as_str().unwrap();
    assert_eq!(
        w.api(secret, "GET", "/workspaces/casa", None).await.0,
        StatusCode::OK
    );

    let (_, listed) = w.api(t, "GET", &format!("{worker}/tokens"), None).await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);
    assert!(!listed.to_string().contains(secret));

    let path = format!("{worker}/tokens/{}", token["id"].as_str().unwrap());
    assert_eq!(
        w.api(t, "DELETE", &path, None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        w.api(secret, "GET", "/me", None).await.0,
        StatusCode::UNAUTHORIZED
    );

    let role = Some(json!({ "role": "viewer" }));
    let (_, changed) = w.api(t, "PATCH", &worker, role.clone()).await;
    assert_eq!(changed["role"], "viewer");
    assert_eq!(
        w.api(t, "DELETE", &worker, None).await.0,
        StatusCode::NO_CONTENT
    );

    let member = "/workspaces/casa/members/outsider";
    assert_eq!(w.api(t, "PUT", member, role).await.0, StatusCode::OK);
    let removed = w.api(t, "DELETE", member, None).await;
    assert_eq!(removed, (StatusCode::OK, json!({ "agents": [] })));
    let renamed = w
        .api(
            t,
            "PATCH",
            "/workspaces/casa",
            Some(json!({ "name": "Lar" })),
        )
        .await;
    assert_eq!(renamed.1["name"], "Lar");
}

#[tokio::test]
async fn errors_have_one_shape() {
    let w = World::new();
    let viewer = w.agent("casa", "viewer", Role::Viewer).token;
    let boss = w.agent("casa", "boss", Role::Admin).token;
    let agents = "/workspaces/casa/agents";
    let bad_name = Some(json!({ "name": "Not A Handle", "role": "member" }));
    for (token, method, path, body, status, code) in [
        ("nope", "GET", "/me", None, 401, "unauthenticated"),
        (&viewer, "GET", "/workspaces/loja", None, 404, "not_found"),
        (&viewer, "GET", "/nothing/here", None, 404, "not_found"),
        (&viewer, "DELETE", "/me", None, 405, "method_not_allowed"),
        (&viewer, "POST", agents, bad_name.clone(), 403, "forbidden"),
        (&boss, "POST", agents, bad_name, 422, "invalid"),
        (
            &boss,
            "POST",
            agents,
            Some(json!({ "name": "x" })),
            400,
            "bad_request",
        ),
        (
            &boss,
            "GET",
            "/workspaces?limit=x",
            None,
            400,
            "bad_request",
        ),
        (
            &boss,
            "GET",
            "/workspaces?cursor=%21",
            None,
            400,
            "bad_request",
        ),
        (
            &boss,
            "GET",
            "/workspaces/casa/search",
            None,
            400,
            "bad_request",
        ),
    ] {
        let (got, answer) = w.api(token, method, path, body).await;
        let error = &answer["error"];
        assert_eq!(
            (got.as_u16(), error["code"].as_str()),
            (status, Some(code)),
            "{path}"
        );
        assert!(error["message"].is_string());
        assert_eq!(error["field"].is_string(), code == "invalid");
    }
}

#[tokio::test]
async fn lists_page_through_everything_once() {
    let w = World::new();
    let token = w.agent("casa", "a0", Role::Admin).token;
    for n in 1..5 {
        w.agent("casa", &format!("a{n}"), Role::Viewer);
    }
    // Its first call is an event too.
    w.api(&token, "GET", "/me", None).await;
    for (path, key, total) in [
        ("/workspaces/casa/agents?limit=2", "name", 5),
        ("/workspaces/casa/search?q=a&limit=2", "id", 5),
        // The workspace, 2 members, an agent and a token 5 times, and that a0 connected.
        ("/workspaces/casa/events?limit=2", "id", 14),
    ] {
        let mut seen: Vec<Value> = Vec::new();
        let mut cursor = String::new();
        loop {
            let (_, page) = w.api(&token, "GET", &format!("{path}{cursor}"), None).await;
            let items = page["items"].as_array().unwrap();
            assert!((1..=2).contains(&items.len()), "{path}: {page}");
            seen.extend(items.iter().map(|item| item[key].clone()));
            match page["next_cursor"].as_str() {
                Some(next) => cursor = format!("&cursor={next}"),
                None => break,
            }
        }
        assert_eq!(seen.len(), total, "{path}");
        seen.sort_by_key(Value::to_string);
        seen.dedup();
        assert_eq!(seen.len(), total, "{path}");
    }
}

#[tokio::test]
async fn members_are_read_by_all_and_changed_by_admins() {
    let w = World::new();
    let viewer = w.agent("casa", "viewer", Role::Viewer).token;
    let member = w.agent("casa", "member", Role::Member).token;
    let boss = w.agent("casa", "boss", Role::Admin).token;
    let spy = w.agent("loja", "spy", Role::Admin).token;
    let rui = "/workspaces/casa/members/rui";
    let role = |role: &str| Some(json!({ "role": role }));

    let (status, shown) = w.api(&viewer, "GET", rui, None).await;
    assert_eq!((status, &shown["role"]), (StatusCode::OK, &json!("viewer")));
    for token in [&viewer, &member] {
        assert_eq!(w.api(token, "PATCH", rui, role("member")).await.0, 403);
    }
    // To another workspace there is nobody, nor a workspace to be in.
    for (method, body) in [("GET", None), ("PATCH", role("member"))] {
        assert_eq!(w.api(&spy, method, rui, body.clone()).await.0, 404);
        let elsewhere = "/workspaces/loja/members/rui";
        assert_eq!(w.api(&spy, method, elsewhere, body).await.0, 404);
    }

    let events = || w.count("SELECT count(*) FROM events WHERE subject_type = 'member'");
    let before = events();
    assert_eq!(
        w.api(&boss, "PATCH", rui, role("member")).await.1["role"],
        "member"
    );
    assert_eq!(events(), before + 1);
    // What changes nothing is no event.
    assert_eq!(w.api(&boss, "PATCH", rui, role("member")).await.0, 200);
    // It never adds, and an account that is not here is as good as none.
    for nobody in ["outsider", "nobody"] {
        let path = format!("/workspaces/casa/members/{nobody}");
        let (status, answer) = w.api(&boss, "PATCH", &path, role("viewer")).await;
        assert_eq!(status, 404);
        assert_eq!(answer["error"]["message"], "member not found");
    }
    // Who is an admin is for people to say.
    assert_eq!(w.api(&boss, "PATCH", rui, role("admin")).await.0, 403);
    let root = "/workspaces/casa/members/root";
    assert_eq!(w.api(&boss, "PATCH", root, role("viewer")).await.0, 403);
    assert_eq!(events(), before + 1);
}

#[tokio::test]
async fn a_refusal_lists_the_projects_and_boards_there_are() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    let ask = async |method: &str, path: &str, body: Option<Value>| {
        w.api(&bot.token, method, &format!("/workspaces/casa{path}"), body)
            .await
    };
    let (status, all) = ask("GET", "/projects", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(all["items"][0]["slug"], "casa");
    // With one, compact cards and the tree say nothing of it.
    ask("POST", "/cards", Some(json!({ "title": "One" }))).await;
    let page = json!({ "title": "Home" });
    ask("POST", "/pages", Some(page)).await;
    assert!(ask("GET", "/cards", None).await.1["items"][0]["project"].is_null());
    assert!(ask("GET", "/tree", None).await.1["items"][0]["project"].is_null());

    let (status, site) = ask("POST", "/projects", Some(json!({ "name": "Site" }))).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        ask("GET", "/cards", None).await.1["items"][0]["project"],
        "casa"
    );
    assert_eq!(
        ask("GET", "/tree", None).await.1["items"][0]["project"],
        "casa"
    );

    let (status, refused) = ask("POST", "/cards", Some(json!({ "title": "x" }))).await;
    let error = &refused["error"];
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        (&error["code"], &error["field"], &error["reason"]),
        (
            &json!("invalid"),
            &json!("project"),
            &json!("which_project")
        )
    );
    assert_eq!(error["projects"][1]["slug"], "site");
    // What a client of 2.2.0 can do with it.
    let board = &error["boards"][1];
    assert_eq!(board["project"], "site");
    let new = json!({ "title": "x", "board": board["id"] });
    let (status, card) = ask("POST", "/cards", Some(new)).await;
    assert_eq!(
        (status, &card["key"]),
        (StatusCode::CREATED, &json!("SIT-1"))
    );
    assert_eq!(card["project"]["id"], site["id"]);

    let (status, refused) = ask("GET", "/boards/Board", None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused["error"]["reason"], "which_board");
    assert_eq!(refused["error"]["boards"].as_array().unwrap().len(), 2);
    assert_eq!(
        ask("GET", "/boards/Board?project=site", None).await.0,
        StatusCode::OK
    );
    for (method, body) in [("GET", None), ("PUT", Some(json!({ "prefix": "X" })))] {
        let boss = w.agent(
            "casa",
            &format!("boss-{}", method.to_lowercase()),
            Role::Admin,
        );
        let path = "/workspaces/casa/card-prefix";
        let (status, refused) = w.api(&boss.token, method, path, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(refused["error"]["reason"], "which_project");
    }
    let (_, prefix) = ask("GET", "/card-prefix?project=site", None).await;
    assert_eq!(prefix, json!({ "prefix": "SIT" }));

    // One change at a time, and what archiving refuses.
    let id = board["id"].as_str().unwrap();
    let both = json!({ "project": "casa", "archived": true });
    let (status, _) = ask("PATCH", &format!("/boards/{id}"), Some(both)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let archive = || Some(json!({ "archived": true }));
    let (status, gone) = ask("PATCH", "/projects/site", archive()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(gone["archived_at"].is_string());
    let (status, last) = ask("PATCH", "/projects/casa", archive()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(last["error"]["reason"], "only_project");
}
