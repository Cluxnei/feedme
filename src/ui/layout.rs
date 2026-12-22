use maud::{DOCTYPE, Html, html};

use super::PRODUCT;

const VERSION: &str = env!("ASSET_VERSION");

#[derive(Default)]
pub struct Document<'a> {
    pub title: &'a str,
    /// `light` or `dark` to force a theme; None follows the system.
    pub theme: Option<&'a str>,
    /// The event stream that keeps the page's live regions fresh.
    pub events: Option<String>,
}

/// The whole HTML page around `body`.
pub fn document(document: Document, body: Html) -> Html {
    html! {
        (DOCTYPE)
        html lang="pt-BR" data-theme=[document.theme] {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover";
                title { (document.title) " · " (PRODUCT) }
                meta name="theme-color" content="#faf9f6" media="(prefers-color-scheme: light)";
                meta name="theme-color" content="#161614" media="(prefers-color-scheme: dark)";
                link rel="icon" href={ "/assets/favicon.svg?v=" (VERSION) } type="image/svg+xml";
                link rel="stylesheet" href={ "/assets/app.css?v=" (VERSION) };
                script src={ "/assets/live.js?v=" (VERSION) } defer {}
            }
            body data-events=[document.events] { (body) }
        }
    }
}
