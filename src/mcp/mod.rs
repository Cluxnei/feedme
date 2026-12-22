//! The MCP server (`rmcp`, streamable HTTP, at /mcp). Not built yet: its tools will be thin
//! wrappers over `service`, authenticated with the same bearer tokens as `api`.

use axum::Router;

use crate::App;

pub fn router() -> Router<App> {
    Router::new()
}
