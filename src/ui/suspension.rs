//! What a suspended person sees in the place of any page.

use maud::{Html, html};

use super::brand::symbol;
use super::{PRODUCT, Sample};
use crate::Language;
use crate::texts::{say, say_html};
use crate::time::Timestamp;

pub struct Suspended<'a> {
    /// The workspace is, and not the person.
    pub workspace: bool,
    pub ban: bool,
    pub reason: &'a str,
    pub until: Option<Timestamp>,
    pub reference: &'a str,
    /// An email address, a link or a few words. None if the instance does not say.
    pub contact: Option<&'a str>,
}

pub fn suspended(lang: Language, it: &Suspended) -> Html {
    let title = match (it.workspace, it.ban) {
        (true, _) => say!(lang, suspension::this_workspace_suspended),
        (false, false) => say!(lang, suspension::your_account_suspended),
        (false, true) => say!(lang, suspension::your_account_banned),
    };
    html! {
        article.suspended {
            p.row { (symbol()) (PRODUCT) }
            h1 { (title) }
            blockquote { (it.reason) }
            p {
                @if it.workspace {
                    (say!(lang, suspension::nobody_in_can_open_and))
                } @else {
                    (say!(lang, suspension::you_cannot_use_your_account))
                }
            }
            @match it.until {
                Some(until) => p { (say_html!(lang, suspension::ends_on, until = until.absolute(lang))) },
                None => p { (say!(lang, suspension::has_no_end_date)) },
            }
            h2 { (say!(lang, suspension::if_you_disagree)) }
            p {
                (appeal(lang, it.contact)) " "
                (say_html!(lang, suspension::give_this_reference, reference = it.reference))
            }
            p {
                @if it.workspace {
                    a href="/workspaces" { (say!(lang, suspension::your_workspaces)) }
                } @else {
                    a href="/login" { (say!(lang, suspension::log_in_with_another_account)) }
                }
            }
        }
    }
}

fn appeal(lang: Language, contact: Option<&str>) -> Html {
    let Some(contact) = contact else {
        return html! { (say!(lang, suspension::write_to_whoever_runs_this)) };
    };
    let href = if contact.starts_with("https://") {
        Some(contact.to_owned())
    } else if contact.contains('@') && !contact.contains(char::is_whitespace) {
        Some(format!("mailto:{contact}"))
    } else {
        None
    };
    let contact = html! {
        @match href { Some(href) => a href=(href) { (contact) }, None => (contact) }
    };
    say_html!(lang, suspension::can_appeal, contact = contact)
}

pub fn samples(lang: Language) -> Vec<Sample> {
    vec![(
        say!(lang, design::suspended_account),
        suspended(
            lang,
            &Suspended {
                workspace: false,
                ban: false,
                reason: say!(lang, design::your_agents_filled_other_peoples),
                until: Some(Timestamp(1_798_588_800_000)),
                reference: "4f1c09ab27de",
                contact: Some("abuse@example.org"),
            },
        ),
    )]
}
