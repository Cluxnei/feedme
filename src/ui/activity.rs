use maud::{Html, html};

use super::search::excerpt;
use super::{Author, Sample, Who, relative_time};
use crate::Language;
use crate::service::search::Snippet;
use crate::texts::{say, say_html};
use crate::time::Timestamp;

/// One line of the feed: who, what they did (`what` continues the sentence), when. `quote` is what
/// they wrote, in short.
pub fn activity_item(
    lang: Language,
    event_id: i64,
    by: &Author,
    what: Html,
    quote: Option<&Snippet>,
    at: Timestamp,
) -> Html {
    html! {
        li.activity id={ "event-" (event_id) } {
            (by.avatar(lang))
            div {
                p { strong { (by.name()) } " " (what) }
                @if let Some(quote) = quote { p.quote { (excerpt(quote)) } }
            }
            (relative_time(lang, at))
        }
    }
}

pub fn activity_list(items: Html) -> Html {
    html! { ol.activity-list { (items) } }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let by = |who| Author {
        who,
        href: Some("#".into()),
    };
    let system = Author {
        who: Who::System,
        href: None,
    };
    vec![(
        say!(lang, design::activity),
        activity_list(html! {
            (activity_item(lang, 3, &by(Who::Agent("codex-api")), say_html!(
                lang, design::moved_card,
                card = html! { a href="#" { (say!(lang, design::limit_login)) } },
                column = html! { em { (say!(lang, design::in_progress)) } },
            ), None, ago(1)))
            (activity_item(lang, 2, &by(Who::Human("Ana Lima")), say_html!(
                lang, design::commented_on,
                card = html! { a href="#" { (say!(lang, design::publish_image)) } },
            ), Some(&Snippet::sample(say!(lang, design::can_signed_too_release_checklist))), ago(42)))
            (activity_item(lang, 1, &system, say_html!(lang, design::added_rui_costa_as_viewer), None, ago(1500)))
        }),
    )]
}
