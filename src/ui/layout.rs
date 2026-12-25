use maud::{DOCTYPE, Html, html};

use super::{PRODUCT, basics::ago_words};
use crate::Language;

pub(crate) const VERSION: &str = env!("ASSET_VERSION");
/// The styles of what `ui::markdown` makes besides words.
pub(super) const RICH: &str = concat!("/assets/rich.css?v=", env!("ASSET_VERSION"));

pub struct Document<'a> {
    pub lang: Language,
    pub title: &'a str,
    /// `light` or `dark` to force a theme; None follows the system.
    pub theme: Option<&'a str>,
    /// The event stream that keeps the page's live regions fresh.
    pub events: Option<String>,
    /// The top of the page is the brand's orange.
    pub orange: bool,
}

impl<'a> Document<'a> {
    /// A page that follows the system's theme, and no events.
    pub fn new(lang: Language, title: &'a str) -> Self {
        Self {
            lang,
            title,
            theme: None,
            events: None,
            orange: false,
        }
    }
}

/// The whole HTML page around `body`.
pub fn document(document: Document, body: Html) -> Html {
    html! {
        (DOCTYPE)
        html lang=(document.lang.code()) dir=(document.lang.direction()) data-theme=[document.theme] {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover";
                title { (document.title) " · " (PRODUCT) }
                // Around the page, on a phone.
                @if document.orange {
                    meta name="theme-color" content="#ff5b1f";
                } @else {
                    meta name="theme-color" content="#fdf4ec" media="(prefers-color-scheme: light)";
                    meta name="theme-color" content="#171310" media="(prefers-color-scheme: dark)";
                }
                link rel="icon" href={ "/assets/favicon.svg?v=" (VERSION) } type="image/svg+xml";
                link rel="preload" href={ "/assets/font.woff2?v=" (VERSION) } as="font" type="font/woff2" crossorigin;
                link rel="stylesheet" href={ "/assets/app.css?v=" (VERSION) };
                // A text brings it, but a live update replaces the text, and its styles would blink.
                @if body.clone().into_string().contains(RICH) { link rel="stylesheet" href=(RICH); }
                script src={ "/assets/live.js?v=" (VERSION) } defer {}
            }
            // The script takes the words of relative times from here.
            body data-events=[document.events] data-ago=(ago_words(document.lang)) {
                (body)
                // What live.js has to say to who does not see it. Never in a live region: whatever is announced has to be
                // there from the start, and one that a live update puts in again may be read again.
                p #said.unseen role="status" {}
            }
        }
    }
}
