//! What is said on the frames of a canvas: the pins over one, a comment with its replies, and the panel that
//! assets/canvas/canvas.js shows them in.

use maud::{Html, html};

use super::comment::{CommentForm, comment_form};
use super::live_region;
use super::shell::csrf_field;
use super::wiki::byline;
use super::{Author, Sample, Who, comment::comment, markdown};
use crate::Language;
use crate::texts::{say, say_html};
use crate::time::Timestamp;

/// Ids of the parts. What the script looks for, it knows by the same.
const TALK: &str = "canvas:talk";
const HINT: &str = "canvas:hint";
const NEW: &str = "canvas:new";

pub struct Pin<'a> {
    pub id: &'a str,
    pub number: i64,
    /// Who wrote it.
    pub by: &'a str,
    /// The page of the comment.
    pub href: String,
    /// The version that it was made on.
    pub version: i64,
    /// Whether the frame shows a newer one.
    pub old: bool,
    pub resolved: bool,
    /// Fractions of the frame's width and height.
    pub at: (f64, f64),
}

/// The pins of a frame. The script puts each where it says, over the frame.
pub fn pins(lang: Language, pins: &[Pin]) -> Html {
    html! {
        span.pins {
            @for pin in pins {
                @let label = match pin.old {
                    true => say!(lang, canvas::pin_old, number = pin.number, name = pin.by, version = pin.version),
                    false => say!(lang, canvas::pin, number = pin.number, name = pin.by),
                };
                a.pin.old[pin.old].done[pin.resolved] href=(pin.href) data-comment=(pin.id) data-x=(pin.at.0) data-y=(pin.at.1)
                    aria-label=(label) title=(label) { (pin.number) }
            }
        }
    }
}

/// The version that a comment was made on, if the frame has a newer one.
pub struct OldVersion {
    pub number: i64,
    pub href: String,
    pub current: i64,
}

pub struct Thread<'a> {
    pub id: &'a str,
    /// Which comment of the frame it is.
    pub number: Option<i64>,
    /// Its own page.
    pub href: &'a str,
    /// Whether it is about a point of the frame.
    pub pointed: bool,
    pub old: Option<OldVersion>,
    pub resolved: Option<(Author<'a>, Timestamp)>,
    /// What was said: `ui::comment`, the first and the answers to it.
    pub said: Vec<Html>,
    /// Whether whoever looks may answer and resolve it.
    pub may_answer: bool,
}

fn heading(lang: Language, number: Option<i64>) -> String {
    match number {
        Some(number) => say!(lang, canvas::comment_number, number = number),
        None => say!(lang, comment::field).into(),
    }
}

fn thread_body(lang: Language, thread: &Thread) -> Html {
    html! {
        @if !thread.pointed { p.muted { (say!(lang, canvas::about_all)) } }
        @if let Some(old) = &thread.old {
            p.muted {
                (say_html!(lang, canvas::made_on_old, number = old.number, current = old.current;
                    old: |text| html! { a href=(old.href) { (text) } }))
            }
        }
        @if let Some((by, at)) = &thread.resolved {
            p { (byline(lang, by, html! { (say!(lang, canvas::resolved_this)) }, *at)) }
        }
        @for said in &thread.said { (said) }
    }
}

/// One of the comments of a frame, in the list of them.
pub fn listed_thread(lang: Language, thread: &Thread) -> Html {
    html! {
        article.thread id={ "thread-" (thread.id) } {
            h3 { a href=(thread.href) data-comment=(thread.id) { (heading(lang, thread.number)) } }
            (thread_body(lang, thread))
            @if thread.may_answer {
                p.thread-reply { a href=(thread.href) data-comment=(thread.id) { (say!(lang, canvas::reply)) } }
            }
        }
    }
}

/// One by itself, without the form for an answer. `csrf` is for resolving it.
pub fn thread(lang: Language, thread: &Thread, csrf: &str) -> Html {
    html! {
        h2 { (heading(lang, thread.number)) }
        (thread_body(lang, thread))
        @if thread.may_answer {
            form.thread-state method="post" action={ (thread.href) "/state" } {
                (csrf_field(csrf))
                input type="hidden" name="resolved" value=(thread.resolved.is_none());
                button id={ "state-" (thread.id) } {
                    @if thread.resolved.is_some() { (say!(lang, canvas::reopen)) } @else { (say!(lang, canvas::resolve)) }
                }
            }
        }
    }
}

/// What the panel takes out of the page of a comment: `followed`, which is live, and what is written under it. `id` is the
/// comment's, if there is one yet.
pub fn thread_view(id: Option<&str>, followed: Html, form: Html) -> Html {
    html! {
        section.thread-view data-comment=[id] tabindex="-1" { (followed) (form) }
    }
}

/// The panel, on every page that shows frames. With `form`, whoever looks may comment: what is in the template is a
/// cross to choose a point with, the pin of what is being written, and its form.
pub fn talk(lang: Language, form: Option<&CommentForm>) -> Html {
    let close = say!(lang, canvas::close);
    html! {
        div.talk #(TALK) popover="manual" role="dialog" aria-label=(say!(lang, canvas::comments)) data-failed=(say!(lang, canvas::not_sent)) {
            button.quiet type="button" data-act="close" aria-label=(close) title=(close) {
                svg viewBox="0 0 16 16" aria-hidden="true" { path d="M3.5 3.5l9 9M12.5 3.5l-9 9" {} }
            }
            div {}
        }
        @if let Some(form) = form {
            div.talk-hint #(HINT) popover="manual" {
                span { (say!(lang, canvas::click_to_comment)) }
                button type="button" data-act="stop" { (say!(lang, canvas::stop_commenting)) }
            }
            template #(NEW) {
                button.cross type="button" data-name=(say!(lang, canvas::choose_point, title = "$title"))
                    data-at=(say!(lang, canvas::point_at, x = "$x", y = "$y")) {}
                button.pin.mine type="button" aria-label=(say!(lang, canvas::your_draft)) title=(say!(lang, canvas::your_draft)) { "…" }
                (thread_view(None, html! {
                    h2 { (say!(lang, canvas::new_comment)) }
                    p.newer hidden { (say!(lang, canvas::newer_meanwhile)) }
                }, comment_form(lang, form)))
            }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let by = |who| Author {
        who,
        href: Some("#".into()),
    };
    let (ana, codex) = (Who::Human("Ana Lima"), Who::Agent("codex-api"));
    let said = vec![
        comment(
            lang,
            "sample-1",
            &by(ana),
            markdown(lang, say!(lang, design::can_count_per_address_and)),
            ago(12),
            false,
            Some("#"),
        ),
        comment(
            lang,
            "sample-2",
            &by(codex),
            markdown(lang, say!(lang, design::yes_this_how_throttle_rs)),
            ago(4),
            false,
            None,
        ),
    ];
    let sample = Thread {
        id: "sample",
        number: Some(3),
        href: "#",
        pointed: true,
        old: Some(OldVersion {
            number: 2,
            href: "#".into(),
            current: 3,
        }),
        resolved: Some((by(codex), ago(2))),
        said,
        may_answer: true,
    };
    let form = CommentForm {
        action: "#",
        csrf: "",
        author: "",
        text: "",
        unsent: false,
        lost_images: false,
        refused: None,
        images: None,
        edited_at: None,
        cancel: None,
        reply: true,
    };
    let pin = |id, number, old, resolved| Pin {
        id,
        number,
        by: "Ana Lima",
        href: "#".into(),
        version: 2,
        old,
        resolved,
        at: (0.0, 0.0),
    };
    let kinds = [
        pin("a", 1, false, false),
        pin("b", 2, true, false),
        pin("c", 3, false, true),
    ];
    vec![(
        say!(lang, design::frame_comments),
        html! {
            div.talk-sample {
                (pins(lang, &kinds))
                (thread_view(None, live_region("", &["none"], thread(lang, &sample, "")), comment_form(lang, &form)))
            }
        },
    )]
}
