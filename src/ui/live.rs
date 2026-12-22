use maud::{Html, html};

/// A part of the page that follows the event stream (assets/live.js). When an event about one of
/// the `on` subject types arrives, or about anything if `on` is empty, the script fetches `url`
/// and swaps its answer in, so `url` must render exactly what `content` is.
///
/// Give the elements inside an `id` that stays theirs: the ones that were not there before are
/// highlighted, `<details>` keep their open state, and what scrolls keeps its position. Keep forms outside.
pub fn live_region(url: &str, on: &[&str], content: Html) -> Html {
    html! {
        div data-live=(url) data-live-on=(on.join(" ")) { (content) }
    }
}
