//! What the API can do, the command line and the MCP server can, or it is written here why not. A route
//! that is in no line of `ROUTES` fails, and so does a line whose route, command or tool is gone.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use Cover::{By, Not};
use common::World;
use feedme::service::Role;
use rmcp::model::{ProtocolVersion, Tool};
use rmcp::service::RunningService;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{ClientLifecycleMode, ClientServiceExt, RoleClient};
use serde_json::json;

enum Cover {
    /// `card list --ready`: a command and its options. `read_page outline`, `update_claim
    /// action=release`: a tool, its arguments, and their values where there is a choice.
    By(&'static str),
    /// Nothing does it, and why.
    Not(&'static str),
}

const ACCESS: Cover = Not("who may do what is not for a session that reads what others wrote");
const TOKEN: Cover = Not("what a tool answers stays in the conversation, which is no place for it");

/// Method and path after `/api/v1/workspaces/{ws}`, or after `/api/v1` with a `/` more.
const ROUTES: &[(&str, Cover, Cover)] = &[
    ("GET //me", By("whoami"), By("overview")),
    ("GET //me/limits", By("limits"), By("overview")),
    (
        "GET //workspaces",
        Not("a token has one workspace, which whoami and workspace show name"),
        Not("a token has one workspace, which overview names"),
    ),
    (
        "POST //codes/exchange",
        By("login --code"),
        Not("it is how a client without a token gets one, and a tool call has one"),
    ),
    ("GET ", By("workspace show"), By("overview")),
    (
        "PATCH ",
        By("workspace rename"),
        Not("done once, by whoever sets the workspace up"),
    ),
    ("GET /members", By("member list"), By("overview people")),
    (
        "GET /members/{username}",
        By("member show"),
        By("overview people"),
    ),
    (
        "PUT /members/{username}",
        Not("adding somebody by username ends when there are invitations"),
        ACCESS,
    ),
    ("PATCH /members/{username}", By("member set-role"), ACCESS),
    ("DELETE /members/{username}", By("member remove"), ACCESS),
    ("GET /agents", By("agent list"), By("overview people")),
    ("POST /agents", By("agent create"), ACCESS),
    (
        "GET /agents/{agent}",
        By("agent show"),
        By("overview people"),
    ),
    ("PATCH /agents/{agent}", By("agent set-role"), ACCESS),
    ("DELETE /agents/{agent}", By("agent deactivate"), ACCESS),
    ("GET /agents/{agent}/tokens", By("token list"), ACCESS),
    ("POST /agents/{agent}/tokens", By("token create"), TOKEN),
    (
        "DELETE /agents/{agent}/tokens/{token}",
        By("token revoke"),
        ACCESS,
    ),
    (
        "POST /agents/{agent}/tokens/{token}/replace",
        By("token replace"),
        TOKEN,
    ),
    ("POST /agents/{agent}/codes", By("agent connect"), TOKEN),
    ("GET /events", By("activity"), By("activity")),
    (
        "GET /events/stream",
        By("activity --follow"),
        Not("a tool answers once: activity is asked again"),
    ),
    ("GET /search", By("search"), By("search")),
    ("POST /reports", By("report"), By("report_abuse")),
    ("GET /projects", By("project list"), By("overview")),
    (
        "POST /projects",
        By("project create"),
        By("organize_board action=create_project"),
    ),
    (
        "GET /projects/{project}",
        By("project show"),
        By("overview"),
    ),
    (
        "PATCH /projects/{project}",
        By("project rename"),
        By("organize_board action=rename_project"),
    ),
    ("GET /boards", By("board list"), By("overview")),
    (
        "POST /boards",
        By("board create"),
        By("organize_board action=create_board"),
    ),
    ("GET /boards/{board}", By("board show"), By("overview")),
    (
        "PATCH /boards/{board}",
        By("board rename"),
        By("organize_board action=rename_board"),
    ),
    (
        "POST /boards/{board}/columns",
        By("column create"),
        By("organize_board action=create_column"),
    ),
    (
        "PATCH /boards/{board}/columns/{column}",
        By("column move"),
        By("organize_board action=move_column"),
    ),
    (
        "DELETE /boards/{board}/columns/{column}",
        By("column delete"),
        By("organize_board action=delete_column"),
    ),
    (
        "GET /card-prefix",
        By("board prefix"),
        Not("every card's key begins with it"),
    ),
    (
        "PUT /card-prefix",
        By("board prefix"),
        Not("done once, by whoever sets the workspace up"),
    ),
    ("GET /cards", By("card list"), By("list_cards")),
    ("POST /cards", By("card create"), By("create_card")),
    ("GET /cards/{card}", By("card show"), By("get_card")),
    ("PATCH /cards/{card}", By("card edit"), By("update_card")),
    (
        "POST /cards/claim",
        By("card claim --next"),
        By("claim_card"),
    ),
    (
        "POST /cards/{card}/heartbeat",
        By("card heartbeat"),
        By("update_claim action=heartbeat"),
    ),
    (
        "POST /cards/{card}/release",
        By("card release"),
        By("update_claim action=release"),
    ),
    (
        "POST /cards/{card}/complete",
        By("card done"),
        By("update_claim action=complete"),
    ),
    (
        "PUT /cards/{card}/blockers/{blocker}",
        By("card block"),
        By("update_card add_blocker"),
    ),
    (
        "DELETE /cards/{card}/blockers/{blocker}",
        By("card unblock"),
        By("update_card remove_blocker"),
    ),
    (
        "PUT /cards/{card}/pages/{page}",
        By("card link"),
        By("update_card link_page"),
    ),
    (
        "DELETE /cards/{card}/pages/{page}",
        By("card unlink"),
        By("update_card unlink_page"),
    ),
    (
        "GET /cards/{card}/mentions",
        By("card mentions"),
        By("get_card"),
    ),
    (
        "GET /cards/{card}/comments",
        By("card comments"),
        By("get_card comments_cursor"),
    ),
    (
        "POST /cards/{card}/comments",
        By("card comment"),
        By("comment_on_card"),
    ),
    (
        "PATCH /cards/{card}/comments/{comment}",
        By("card comment --edit"),
        By("comment_on_card replaces"),
    ),
    (
        "GET /cards/{card}/attachments",
        By("attachment list --card"),
        By("get_card"),
    ),
    (
        "POST /cards/{card}/attachments",
        By("card attach"),
        By("attach_file card"),
    ),
    ("GET /tree", By("page tree"), By("list_pages")),
    ("GET /pages", By("page list"), By("list_pages archived")),
    ("POST /pages", By("page create"), By("create_page")),
    ("GET /pages/{page}", By("page show"), By("read_page")),
    ("PATCH /pages/{page}", By("page edit"), By("edit_page")),
    (
        "PUT /pages/{page}/slug",
        By("page rename"),
        By("organize_page slug"),
    ),
    (
        "PUT /pages/{page}/labels",
        By("page label"),
        By("organize_page labels"),
    ),
    (
        "POST /pages/{page}/move",
        By("page move"),
        By("organize_page parent"),
    ),
    (
        "POST /pages/{page}/archive",
        By("page archive"),
        By("organize_page archived"),
    ),
    (
        "POST /pages/{page}/unarchive",
        By("page unarchive"),
        By("organize_page archived"),
    ),
    (
        "GET /pages/{page}/backlinks",
        By("page backlinks"),
        By("read_page backlinks"),
    ),
    (
        "GET /pages/{page}/versions",
        By("page versions"),
        By("activity page"),
    ),
    (
        "GET /pages/{page}/versions/{version}",
        By("page show --at"),
        By("read_page version"),
    ),
    (
        "POST /pages/{page}/versions/{version}/restore",
        By("page restore"),
        By("edit_page restore"),
    ),
    (
        "GET /pages/{page}/diff",
        By("page diff"),
        By("read_page diff_from"),
    ),
    (
        "GET /pages/{page}/attachments",
        By("attachment list --page"),
        By("read_page"),
    ),
    (
        "POST /pages/{page}/attachments",
        By("page attach"),
        By("attach_file page"),
    ),
    ("GET /canvases", By("canvas list"), By("read_canvas")),
    (
        "POST /canvases",
        By("canvas create"),
        By("organize_canvas name"),
    ),
    (
        "GET /canvases/{canvas}",
        By("canvas show"),
        By("read_canvas canvas"),
    ),
    (
        "PATCH /canvases/{canvas}",
        By("canvas rename"),
        By("organize_canvas canvas"),
    ),
    (
        "GET /canvases/{canvas}/frames",
        By("frame list"),
        By("read_canvas canvas"),
    ),
    (
        "POST /canvases/{canvas}/frames",
        By("frame create"),
        By("publish_frame canvas"),
    ),
    (
        "GET /frames/{frame}",
        By("frame show"),
        By("read_canvas frame"),
    ),
    (
        "PATCH /frames/{frame}",
        By("frame move"),
        By("organize_canvas frame"),
    ),
    (
        "GET /frames/{frame}/versions",
        By("frame versions"),
        By("activity frame"),
    ),
    (
        "POST /frames/{frame}/versions",
        By("frame publish"),
        By("publish_frame frame"),
    ),
    (
        "GET /frames/{frame}/versions/{version}",
        By("frame show --at"),
        By("read_canvas version"),
    ),
    (
        "POST /frames/{frame}/versions/{version}/restore",
        By("frame restore"),
        By("publish_frame restore"),
    ),
    (
        "GET /frames/{frame}/comments",
        By("frame comments"),
        By("read_canvas frame"),
    ),
    (
        "POST /frames/{frame}/comments",
        By("frame comment"),
        By("comment_on_frame"),
    ),
    (
        "PATCH /frames/{frame}/comments/{comment}",
        By("frame resolve"),
        By("comment_on_frame resolved"),
    ),
    (
        "PUT /cards/{card}/frames/{frame}",
        By("frame link"),
        By("organize_canvas link_card"),
    ),
    (
        "DELETE /cards/{card}/frames/{frame}",
        By("frame unlink"),
        By("organize_canvas unlink_card"),
    ),
    (
        "GET /attachments",
        By("attachment list"),
        Not("a card and a page come with theirs, and search finds one by its name"),
    ),
    (
        "GET /attachments/{id}",
        Not("attachment list prints the same, and attachment get gives the file"),
        By("view_file"),
    ),
    (
        "DELETE /attachments/{id}",
        By("attachment remove"),
        By("attach_file remove"),
    ),
    (
        "GET /attachments/{id}/content",
        By("attachment get"),
        By("view_file"),
    ),
];

/// The methods and paths of the API, as `ROUTES` has them. axum has no way to ask but to print.
fn routes(w: &World) -> BTreeSet<String> {
    let text = format!("{:?}", w.router());
    // Up to the routers of the fallbacks, which have no routes.
    let text = text.split("fallback_router").next().unwrap();
    let (routes, paths) = text.split_once("paths: {").expect("the paths of a router");
    fn id(text: &str) -> &str {
        text.split(')').next().unwrap()
    }
    let methods: BTreeMap<&str, &str> = routes
        .split("RouteId(")
        .skip(1)
        .map(|route| {
            let allow = route.split("allow_header: Bytes(b\"").nth(1);
            let allow = allow.expect("the methods of a route").split('"').next();
            (id(route), allow.unwrap())
        })
        .collect();
    let mut found = BTreeSet::new();
    for route in paths.split("RouteId(").skip(1) {
        let path = route.split('"').nth(1).expect("the path of a route");
        let Some(path) = path.strip_prefix("/api/v1") else {
            continue;
        };
        let path = match path.strip_prefix("/workspaces/{ws}") {
            Some(inside) => inside.to_owned(),
            None => format!("/{path}"),
        };
        for method in methods[id(route)].split(',').filter(|m| *m != "HEAD") {
            found.insert(format!("{method} {path}"));
        }
    }
    found
}

/// Each route of the API with something in the place of each `{name}`, as `World::api` takes them.
fn addresses(w: &World) -> Vec<(String, String)> {
    let one = |route: String| {
        let (method, path) = route.split_once(' ').unwrap();
        let path = match path.strip_prefix("//") {
            Some(outside) => format!("/{outside}"),
            None => format!("/workspaces/casa{path}"),
        };
        let mut filled = String::new();
        for part in path.split('/').skip(1) {
            filled += if part.starts_with('{') { "/x" } else { "/" };
            filled += if part.starts_with('{') { "" } else { part };
        }
        (method.to_owned(), filled)
    };
    routes(w).into_iter().map(one).collect()
}

#[tokio::test]
async fn every_route_refuses_a_parameter_that_it_does_not_know() {
    let w = World::new();
    let token = w.agent("casa", "asks", Role::Admin).token;
    for (method, path) in addresses(&w) {
        let (status, answer) = w
            .api(&token, &method, &format!("{path}?nonsense=1"), None)
            .await;
        let error = &answer["error"];
        assert_eq!(
            (status.as_u16(), &error["code"], &error["field"]),
            (422, &json!("invalid"), &json!("nonsense")),
            "{method} {path}: {answer}"
        );
    }
    // It names the ones there are.
    let cards = "/workspaces/casa/cards?limit=5&status=done";
    let (status, answer) = w.api(&token, "GET", cards, None).await;
    let message = answer["error"]["message"].as_str().unwrap();
    assert_eq!(status, 422);
    for name in ["status", "column", "q", "view", "limit", "cursor"] {
        assert!(message.contains(&format!("`{name}`")), "{name}: {message}");
    }
    // The address of the MCP server is not the API's: clients put what they like there.
    let request = axum::http::Request::post("/mcp?nonsense=1")
        .header("authorization", format!("Bearer {token}"))
        .body(axum::body::Body::empty());
    assert_ne!(w.send(request.unwrap()).await.status(), 422);
}

#[tokio::test]
async fn a_body_that_is_too_big_is_told_the_limit_on_every_route() {
    let w = World::new();
    let token = w.agent("casa", "writes", Role::Admin).token;
    let big = json!({ "body": "x".repeat(2 * 1024 * 1024) });
    let mut refused = Vec::new();
    for (method, path) in addresses(&w) {
        // Files have a limit of their own.
        if method == "GET" || path.ends_with("/attachments") {
            continue;
        }
        let (status, answer) = w.api(&token, &method, &path, Some(big.clone())).await;
        let message = answer["error"]["message"].as_str().unwrap_or_default();
        assert!(!message.contains("buffer"), "{method} {path}: {message}");
        if status == 413 {
            assert_eq!(answer["error"]["code"], "too_large");
            assert!(message.contains("2 MB"), "{method} {path}: {message}");
            refused.push(format!("{method} {path}"));
        }
    }
    for route in [
        "POST /codes/exchange",
        "POST /workspaces/casa/cards",
        "PATCH /workspaces/casa/pages/x",
        "POST /workspaces/casa/cards/x/heartbeat",
        "POST /workspaces/casa/reports",
    ] {
        assert!(
            refused.iter().any(|one| one == route),
            "{route}: {refused:#?}"
        );
    }
}

#[test]
fn every_route_of_the_api_is_accounted_for() {
    let there = routes(&World::new());
    let listed: Vec<String> = ROUTES.iter().map(|(route, ..)| (*route).into()).collect();
    let once: BTreeSet<String> = listed.iter().cloned().collect();
    assert_eq!(listed.len(), once.len(), "a route has two lines");
    let missing: Vec<_> = there.difference(&once).collect();
    assert!(
        missing.is_empty(),
        "agents cannot do what these do. Give each a command and an argument of a tool, or write why not, \
         in ROUTES: {missing:#?}"
    );
    let gone: Vec<_> = once.difference(&there).collect();
    assert!(gone.is_empty(), "not in the API any more: {gone:#?}");
    for (route, cli, mcp) in ROUTES {
        for cover in [cli, mcp] {
            if let Not(why) = cover {
                assert!(why.len() > 20, "{route}: say why");
            }
        }
    }
}

#[test]
fn the_commands_are_there() {
    let root = feedme::cli::command();
    for (route, cli, _) in ROUTES {
        let By(words) = cli else { continue };
        let mut command = &root;
        for word in words.split(' ') {
            match word.strip_prefix("--") {
                Some(option) => assert!(
                    command
                        .get_arguments()
                        .any(|argument| argument.get_long() == Some(option)),
                    "{route}: no {word} in `{words}`"
                ),
                None => {
                    command = command
                        .find_subcommand(word)
                        .unwrap_or_else(|| panic!("{route}: no command `{words}`"));
                }
            }
        }
        assert!(
            !command.has_subcommands(),
            "{route}: `{words}` is not a whole command"
        );
    }
}

/// The tools as a client gets them.
async fn tools(w: &World) -> Vec<Tool> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let router = w.router();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let token = w.agent("casa", "bot", Role::Viewer).token;
    let config = StreamableHttpClientTransportConfig::with_uri(url).auth_header(token);
    let transport = StreamableHttpClientTransport::from_config(config);
    let mode = ClientLifecycleMode::Discover {
        preferred_versions: vec![ProtocolVersion::V_2026_07_28],
    };
    let client: RunningService<RoleClient, ()> =
        ().serve_with_lifecycle(transport, mode).await.unwrap();
    client.list_all_tools().await.unwrap()
}

#[tokio::test]
async fn the_tools_and_their_arguments_are_there() {
    let tools = tools(&World::new()).await;
    for (route, _, mcp) in ROUTES {
        let By(words) = mcp else { continue };
        let mut words = words.split(' ');
        let name = words.next().unwrap();
        let tool = tools
            .iter()
            .find(|tool| tool.name == name)
            .unwrap_or_else(|| panic!("{route}: no tool {name}"));
        for word in words {
            let (argument, value) = match word.split_once('=') {
                Some((argument, value)) => (argument, Some(value)),
                None => (word, None),
            };
            let schema = &tool.input_schema["properties"][argument];
            assert!(schema.is_object(), "{route}: no {argument} in {name}");
            if let Some(value) = value {
                let values = schema["enum"].as_array().expect("a choice");
                assert!(
                    values.iter().any(|known| known == value),
                    "{route}: no {word} in {name}"
                );
            }
        }
    }
}
