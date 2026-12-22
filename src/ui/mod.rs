//! The design system: plain functions from data to markup, with no access to the database.
//!
//! Each component lives in its own file with its samples, which `/design` shows; its styles are
//! in the stylesheet of the same name under assets/css, or in components.css when small.

pub mod activity;
pub mod avatar;
pub mod basics;
pub mod board;
pub mod brand;
pub mod comment;
pub mod diff;
pub mod layout;
pub mod live;
pub mod login;
pub mod markdown;
pub mod search;
pub mod shell;
pub mod tree;
pub mod wiki;

pub use avatar::{Who, avatar};
pub use basics::{CardLink, Status, card_link, empty_state, page_link, relative_time, status, tag};
pub use live::live_region;
pub use markdown::markdown;

use maud::Html;

/// The product's name, wherever people see it. The only place to change it.
pub const PRODUCT: &str = "feedme";

/// One entry of /design: a title and the component with sample data.
pub type Sample = (&'static str, Html);

/// Everything on /design, in order. A module adds its components to its own file's `samples`.
pub fn samples() -> Vec<Sample> {
    [
        brand::samples(),
        shell::samples(),
        avatar::samples(),
        basics::samples(),
        board::samples(),
        markdown::samples(),
        tree::samples(),
        diff::samples(),
        wiki::samples(),
        activity::samples(),
        comment::samples(),
        search::samples(),
        login::samples(),
    ]
    .into_iter()
    .flatten()
    .collect()
}
