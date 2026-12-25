use maud::{Html, html};

use super::search::excerpt;
use super::shell::page_header_with;
use super::{Author, Sample, Who, avatar, in_column, label, relative_time};
use crate::Language;
use crate::service::board::Kind;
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

/// What happened on the day of `at`, newest first. The day is the one of the dates, in UTC.
pub fn day(lang: Language, at: Timestamp, items: Html) -> Html {
    let date = at.date(lang);
    let near = match Timestamp::now().day() - at.day() {
        0 => Some(say!(lang, activity::today)),
        1 => Some(say!(lang, activity::yesterday)),
        _ => None,
    };
    html! {
        section.day id={ "day-" (at.day()) } {
            h2 { @if let Some(near) = near { (near) " " span.count { (date) } } @else { (date) } }
            (activity_list(items))
        }
    }
}

/// The heading of all that one of them did.
pub fn whose_activity(lang: Language, who: Who, title: &str, live: bool, links: Html) -> Html {
    html! {
        div.whose {
            (avatar(lang, who))
            (page_header_with(lang, title, live, links))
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
        html! {
        (whose_activity(lang, Who::Agent("codex-api"), &say!(lang, activity::activity_of, name = "codex-api"), true, html! {}))
        (day(lang, Timestamp::now(), html! {
            (activity_item(lang, 4, &by(Who::Agent("codex-api")), say_html!(
                lang, activity::labelled_with,
                page = html! { a href="#" { (say!(lang, design::authentication)) } },
                names = html! { (label("api")) " " (label("bug")) },
            ), None, ago(0)))
            (activity_item(lang, 3, &by(Who::Agent("codex-api")), say_html!(
                lang, design::moved_card,
                card = html! { a href="#" { (say!(lang, design::limit_login)) } },
                column = in_column(say!(lang, design::in_progress), Some(Kind::Doing)),
            ), None, ago(1)))
            (activity_item(lang, 2, &by(Who::Human("Ana Lima")), say_html!(
                lang, design::commented_on,
                card = html! { a href="#" { (say!(lang, design::publish_image)) } },
            ), Some(&Snippet::sample(say!(lang, design::can_signed_too_release_checklist))), ago(42)))
            (activity_item(lang, 1, &system, say_html!(lang, design::added_rui_costa_as_viewer), None, ago(1500)))
        }))
        },
    )]
}
