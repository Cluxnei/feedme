//! What a request is called, seen from outside it, on the whole router.

mod common;

use axum::body::Body;
use axum::http::{Request, header};
use common::World;
use feedme::operation::{COMMAND_HEADER, Operation, Surface};
use feedme::service::Role;
use serde_json::json;

async fn named(w: &World, request: Request<Body>) -> Option<(Surface, &'static str)> {
    let response = w.send(request).await;
    let operation = response.extensions().get::<Operation>();
    operation.map(|operation| (operation.surface, operation.name))
}

#[tokio::test]
async fn a_middleware_around_the_router_learns_what_was_asked_for() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Member);
    let request = |method: &str, path: &str| {
        let bearer = format!("Bearer {}", agent.token);
        let request = Request::builder().method(method).uri(path);
        let request = request.header(header::HOST, "feedme.example.com");
        request.header(header::AUTHORIZATION, bearer)
    };
    let me = || request("GET", "/api/v1/me");

    let asked = named(&w, me().body(Body::empty()).unwrap()).await;
    assert_eq!(asked, Some((Surface::Api, "GET /api/v1/me")));
    let command = me().header(COMMAND_HEADER, "whoami");
    let asked = named(&w, command.body(Body::empty()).unwrap()).await;
    assert_eq!(asked, Some((Surface::Cli, "whoami")));
    // What is no command of ours is never repeated, nor one of the operator's, who asks no server.
    for command in ["a secret", "admin init"] {
        let request = me().header(COMMAND_HEADER, command);
        let asked = named(&w, request.body(Body::empty()).unwrap()).await;
        assert_eq!(asked, Some((Surface::Api, "GET /api/v1/me")));
    }
    // Refused before the handler, and still named. The command line asks for no page.
    let page = Request::builder().uri("/w/casa/board");
    let page = page.header(COMMAND_HEADER, "whoami");
    let asked = named(&w, page.body(Body::empty()).unwrap()).await;
    assert_eq!(asked, Some((Surface::Web, "GET /w/{ws}/board")));
    let nowhere = request("GET", "/nowhere/secret");
    let asked = named(&w, nowhere.body(Body::empty()).unwrap()).await;
    assert!(asked.is_none(), "{asked:?}");
    let method = request("SECRET", "/api/v1/me");
    let asked = named(&w, method.body(Body::empty()).unwrap()).await;
    assert!(asked.is_none(), "{asked:?}");

    let call = |name: &str, arguments| {
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        });
        request("POST", "/mcp")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    // The card is not there: what fails is named too.
    let release = json!({"card": "CAS-999", "action": "release"});
    for (name, arguments, operation) in [
        ("overview", json!({}), (Surface::Mcp, "overview")),
        (
            "update_claim",
            release,
            (Surface::Mcp, "update_claim:release"),
        ),
        ("a_secret", json!({}), (Surface::Api, "POST /mcp")),
    ] {
        assert_eq!(named(&w, call(name, arguments)).await, Some(operation));
    }
}
