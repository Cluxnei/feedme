//! The board's endpoints, under /workspaces/{ws}/. None yet.

use axum::Router;

use crate::App;

pub fn router() -> Router<App> {
    Router::new()
}
