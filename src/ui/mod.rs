//! The design system: plain functions from data to markup, with no access to the database.
//!
//! Each component lives in its own file with its samples, which `/design` shows; its styles are
//! in the stylesheet of the same name under assets/css, or in components.css when small. One that
//! says anything takes the reader's language first, and words it with `say!`.

pub mod activity;
pub mod avatar;
pub mod basics;
pub mod board;
pub mod brand;
pub mod canvas;
pub mod comment;
pub mod connect;
pub mod database;
pub mod diff;
pub mod files;
pub mod form;
pub mod frame_comments;
pub mod layout;
pub mod live;
pub mod login;
pub mod markdown;
pub mod overview;
pub mod projects;
pub mod search;
pub mod shell;
pub mod suspension;
pub mod tree;
pub mod usage;
pub mod wiki;

pub use avatar::{Author, Who, avatar};
pub use basics::{
    CardLink, Status, card_link, empty_state, in_column, label, listed, page_link, relative_time,
    sign_of_life, status, tag,
};
pub use live::live_region;
pub use markdown::markdown;

use maud::Html;

use crate::Language;

/// The product's name, wherever people see it. build/texts.rs has it, for the texts to say it too.
pub use crate::texts::PRODUCT;

/// One entry of /design: a title and the component with sample data.
pub type Sample = (&'static str, Html);

/// Everything on /design, in order. A module adds its components to its own file's `samples`.
pub fn samples(lang: Language) -> Vec<Sample> {
    [
        brand::samples(lang),
        shell::samples(lang),
        avatar::samples(lang),
        basics::samples(lang),
        board::samples(lang),
        markdown::samples(lang),
        tree::samples(lang),
        diff::samples(lang),
        wiki::samples(lang),
        canvas::samples(lang),
        frame_comments::samples(lang),
        activity::samples(lang),
        comment::samples(lang),
        files::samples(lang),
        search::samples(lang),
        projects::samples(lang),
        form::samples(lang),
        connect::samples(lang),
        login::samples(lang),
        suspension::samples(lang),
        usage::samples(lang),
        overview::samples(lang),
        database::samples(lang),
    ]
    .into_iter()
    .flatten()
    .collect()
}
