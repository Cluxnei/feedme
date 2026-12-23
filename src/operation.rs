//! What the server is doing now, by a name of ours: a route's pattern, an MCP tool with its action, a command
//! of `feedme`, or a job of the server's own. For what is counted and logged by it.
//!
//! The name is always out of a fixed list, never what a client sent, so it has nothing that people wrote and
//! there are only so many. It follows the request to the thread that works on it: `App::call` takes it along.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, LazyLock, OnceLock, PoisonError, RwLock};

use axum::extract::{MatchedPath, Request};
use axum::http::{HeaderMap, Method};
use axum::middleware::Next;
use axum::response::Response;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::{cli, mcp};

/// The header in which the command line says which of its commands is asking.
pub const COMMAND_HEADER: &str = "feedme-command";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Surface {
    /// A tool.
    Mcp,
    /// A command, over the API.
    Cli,
    /// The API to anyone else, and what else is for programs: `/upload/`, `/healthz`, `/mcp` but for its tools.
    Api,
    Web,
    /// What the server does by itself, now and then.
    Job,
}

/// Cheap to copy, to compare and to keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct Operation {
    pub surface: Surface,
    /// `GET /w/{ws}/board`, `update_claim:release`, `card list`, `usage counts`.
    pub name: &'static str,
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name)
    }
}

static TOOLS: LazyLock<BTreeSet<String>> = LazyLock::new(mcp::operations);
static COMMANDS: LazyLock<BTreeSet<String>> = LazyLock::new(cli::operations);
static ROUTES: LazyLock<RwLock<BTreeSet<&'static str>>> = LazyLock::new(RwLock::default);

impl Operation {
    /// None if no route matched: what was asked for is then only the client's.
    pub fn route(method: &Method, path: Option<&MatchedPath>) -> Option<Self> {
        // A method can be any word.
        let method = match *method {
            Method::GET => "GET",
            Method::HEAD => "HEAD",
            Method::POST => "POST",
            Method::PUT => "PUT",
            Method::PATCH => "PATCH",
            Method::DELETE => "DELETE",
            Method::OPTIONS => "OPTIONS",
            _ => return None,
        };
        let name = kept(format!("{method} {}", path?.as_str()));
        let surface = of_route(name);
        Some(Self { surface, name })
    }

    /// None if there is no such tool. An action that it does not have is left out.
    pub fn tool(name: &str, arguments: &Map<String, Value>) -> Option<Self> {
        let action = arguments.get("action").and_then(Value::as_str);
        let action = action.and_then(|action| TOOLS.get(&format!("{name}:{action}")));
        let name = action.or_else(|| TOOLS.get(name))?;
        let surface = Surface::Mcp;
        Some(Self { surface, name })
    }

    /// None if there is no such command, as from a newer client.
    pub fn command(name: &str) -> Option<Self> {
        let name = COMMANDS.get(name)?;
        let surface = Surface::Cli;
        Some(Self { surface, name })
    }

    pub const fn job(name: &'static str) -> Self {
        let surface = Surface::Job;
        Self { surface, name }
    }

    /// Everything a surface can be asked for, used or not. Tools and commands are known from the start, a tool
    /// with actions both by itself (for a call without a valid one) and with each. Of `Api` and `Web`, only
    /// the routes that were asked for since the start; of `Job`, nothing.
    pub fn all(surface: Surface) -> Vec<Self> {
        let of = |name| Self { surface, name };
        match surface {
            Surface::Mcp => TOOLS.iter().map(|name| of(name)).collect(),
            Surface::Cli => COMMANDS.iter().map(|name| of(name)).collect(),
            Surface::Api | Surface::Web => {
                let routes = ROUTES.read().unwrap_or_else(PoisonError::into_inner);
                let routes = routes.iter().filter(|name| of_route(name) == surface);
                routes.map(|name| of(name)).collect()
            }
            Surface::Job => Vec::new(),
        }
    }

    fn of_request(
        method: &Method,
        path: Option<&MatchedPath>,
        headers: &HeaderMap,
    ) -> Option<Self> {
        let api = path.is_some_and(|path| path.as_str().starts_with("/api/"));
        let command = headers.get(COMMAND_HEADER).filter(|_| api);
        let command = command.and_then(|name| Self::command(name.to_str().ok()?));
        command.or_else(|| Self::route(method, path))
    }
}

fn of_route(name: &str) -> Surface {
    let path = name.split_once(' ').map_or(name, |(_, path)| path);
    let programs = ["/api/", "/mcp", "/upload/", "/healthz"];
    if programs.iter().any(|start| path.starts_with(start)) {
        Surface::Api
    } else {
        Surface::Web
    }
}

/// The same text for as long as the process runs. Only for the patterns of our own routes, which are few.
fn kept(name: String) -> &'static str {
    let known = ROUTES.read().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = known.get(name.as_str()) {
        return known;
    }
    drop(known);
    let mut names = ROUTES.write().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = names.get(name.as_str()) {
        return known;
    }
    let name: &'static str = name.leak();
    names.insert(name);
    name
}

tokio::task_local! {
    static CURRENT: Option<Operation>;
}

/// None outside a request and a job, as in the commands that work on the database file.
pub fn current() -> Option<Operation> {
    CURRENT.try_with(|current| *current).ok().flatten()
}

/// Runs a future as part of `operation`.
pub async fn scope<F: Future>(operation: Option<Operation>, future: F) -> F::Output {
    CURRENT.scope(operation, future).await
}

/// As `scope`, for what blocks.
pub fn during<T>(operation: Option<Operation>, f: impl FnOnce() -> T) -> T {
    CURRENT.sync_scope(operation, f)
}

/// In the extensions of a request to `/mcp`, for the tool that it turns out to call.
#[derive(Clone, Default)]
pub(crate) struct Called(Arc<OnceLock<Operation>>);

impl Called {
    pub fn is(&self, tool: Option<Operation>) {
        if let Some(tool) = tool {
            let _ = self.0.set(tool);
        }
    }
}

/// The middleware that names each request. It needs the route, so it goes on a router that has them all.
/// Those around it find the `Operation` in the extensions of the response, the tool's if one was called.
pub async fn name_request(mut request: Request, next: Next) -> Response {
    let path = request.extensions().get::<MatchedPath>();
    let operation = Operation::of_request(request.method(), path, request.headers());
    let called = Called::default();
    request.extensions_mut().insert(called.clone());
    let mut response = scope(operation, next.run(request)).await;
    if let Some(operation) = called.0.get().copied().or(operation) {
        response.extensions_mut().insert(operation);
    }
    response
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::body::Body;
    use axum::http::StatusCode;
    use axum::routing::any;
    use serde_json::json;
    use tower::ServiceExt;

    use super::*;

    async fn named(method: &str, path: &str, command: Option<&str>) -> String {
        // As `http::router` is put together. It answers what the work, on its own thread, is called.
        async fn answer() -> String {
            let folder = tempfile::tempdir().unwrap();
            let app = crate::App::open(crate::Config::new(folder.path().join("a.db"))).unwrap();
            let name = app.call(|_| Ok(current().map(|operation| operation.to_string())));
            name.await.unwrap().unwrap_or_else(|| "none".into())
        }
        let api = Router::new().route("/cards/{card}", any(answer));
        let router = Router::new()
            .nest("/api/v1", api)
            .route("/w/{ws}/board", any(answer))
            .fallback(answer)
            .layer(axum::middleware::from_fn(name_request));
        let mut request = Request::builder().method(method).uri(path);
        if let Some(command) = command {
            request = request.header(COMMAND_HEADER, command);
        }
        let answer = router.oneshot(request.body(Body::empty()).unwrap());
        let answer = answer.await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
        let outside = answer.extensions().get::<Operation>();
        let outside = outside.map_or("none", |operation| operation.name);
        let body = axum::body::to_bytes(answer.into_body(), 1024).await;
        let inside = String::from_utf8(body.unwrap().to_vec()).unwrap();
        assert_eq!(inside, outside);
        inside
    }

    #[tokio::test]
    async fn a_request_is_named_by_us_and_never_by_the_client() {
        for (method, path, command, name) in [
            (
                "GET",
                "/api/v1/cards/FM-1",
                None,
                "GET /api/v1/cards/{card}",
            ),
            ("GET", "/api/v1/cards/FM-1", Some("card show"), "card show"),
            (
                "GET",
                "/api/v1/cards/FM-1",
                Some("a secret"),
                "GET /api/v1/cards/{card}",
            ),
            // Of the operator, who has the file and asks no server.
            (
                "GET",
                "/api/v1/cards/FM-1",
                Some("admin init"),
                "GET /api/v1/cards/{card}",
            ),
            (
                "GET",
                "/w/casa/board",
                Some("card show"),
                "GET /w/{ws}/board",
            ),
            ("GET", "/a/secret", None, "none"),
            ("SECRET", "/w/casa/board", None, "none"),
        ] {
            assert_eq!(
                named(method, path, command).await,
                name,
                "{method} {path} {command:?}"
            );
        }
    }

    #[test]
    fn a_tool_is_named_with_its_action() {
        let name = |tool, arguments: Value| {
            let operation = Operation::tool(tool, arguments.as_object().unwrap());
            operation.map(|operation| operation.name)
        };
        let release = json!({"card": "FM-1", "action": "release"});
        assert_eq!(name("update_claim", release), Some("update_claim:release"));
        let unknown = json!({"action": "a secret"});
        assert_eq!(name("update_claim", unknown.clone()), Some("update_claim"));
        assert_eq!(name("get_card", unknown), Some("get_card"));
        assert_eq!(name("a secret", json!({})), None);
        let board = json!({"action": "create_board"});
        assert_eq!(
            name("organize_board", board),
            Some("organize_board:create_board")
        );
    }

    #[test]
    fn everything_there_is_can_be_listed() {
        let names = |surface| -> Vec<_> {
            let all = Operation::all(surface).into_iter();
            all.map(|operation| operation.name).collect()
        };
        let tools = names(Surface::Mcp);
        for name in [
            "overview",
            "update_claim:complete",
            "organize_board:move_column",
        ] {
            assert!(tools.contains(&name), "{name} in {tools:?}");
        }
        let commands = names(Surface::Cli);
        for name in ["whoami", "card claim", "page edit"] {
            assert!(commands.contains(&name), "{name} in {commands:?}");
        }
        assert!(!commands.iter().any(|name| name.starts_with("admin")));
        kept("GET /w/{ws}/listed".into());
        assert!(names(Surface::Web).contains(&"GET /w/{ws}/listed"));
        assert!(!names(Surface::Api).contains(&"GET /w/{ws}/listed"));
    }

    #[test]
    fn a_name_is_kept_once() {
        let one = kept("GET /once".into());
        assert!(std::ptr::eq(one, kept("GET /once".into())));
    }
}
