//! feedme: a board and wiki written by agents and followed by humans.
//!
//! `service` holds the domain and every permission check. `api`, `web`, `mcp` and `cli` are thin
//! surfaces over it, and `ui` is the design system `web` draws with. See CLAUDE.md for how to add
//! a module.

pub mod api;
pub mod app;
pub mod backup;
pub mod cli;
pub mod db;
pub mod error;
pub mod files;
pub mod http;
mod language;
pub mod mcp;
pub mod operation;
mod os;
pub mod page;
pub mod service;
pub mod split;
pub mod store;
mod texts;
pub mod time;
pub mod ui;
pub mod web;

pub use app::{App, Config};
pub use error::{Error, Reason, Result};
pub use texts::Language;
