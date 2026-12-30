//! Canvases: the list of them, and one with its frames. assets/canvas/canvas.js makes the surface out of the list of frames,
//! which is all that there is without it.

use maud::{Html, html};

use super::frame_comments::{Pin, pins, talk};
use super::layout::VERSION;
use super::shell::csrf_field;
use super::{Author, Sample, Who, relative_time};
use crate::Language;
use crate::service::canvas::Area;
use crate::texts::say;
use crate::time::Timestamp;

/// What an `<iframe>` with a frame lets it do: run, and nothing else. Its document says the same (web/canvas/document.rs).
pub const SANDBOX: &str = "allow-scripts";

/// The styles, and the script where there are frames to run. Only the pages with something of this ask for them.
pub fn assets(script: bool) -> Html {
    html! {
        link rel="stylesheet" href={ "/assets/canvas.css?v=" (VERSION) };
        @if script { script src={ "/assets/canvas.js?v=" (VERSION) } defer {} }
    }
}

pub struct CanvasItem<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub href: String,
    pub frames: i64,
    pub open_comments: i64,
    /// When something was last published on it.
    pub at: Timestamp,
}

pub fn canvas_list(lang: Language, items: &[CanvasItem]) -> Html {
    html! {
        ul.canvas-list.items {
            @for item in items {
                li id={ "canvas-" (item.id) } {
                    a href=(item.href) { (item.name) }
                    span.facts {
                        span { (say!(lang, canvas::frame_count, count = item.frames)) }
                        @if item.open_comments > 0 {
                            span { (say!(lang, canvas::open_comments, count = item.open_comments)) }
                        }
                        (relative_time(lang, item.at))
                    }
                }
            }
        }
    }
}

pub struct FrameItem<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub href: String,
    /// The address of what it shows. Another one is another version.
    pub document: String,
    /// Where to say that it was moved.
    pub place: String,
    pub area: Area,
    pub version: i64,
    /// Who published that version.
    pub by: Author<'a>,
    pub open_comments: i64,
    /// The comments about a point of it, resolved ones too.
    pub pins: Vec<Pin<'a>>,
}

/// What whoever looks may do with the frames, which is what the buttons above them are for.
#[derive(Clone, Copy, Default)]
pub struct May {
    /// Move and resize them.
    pub place: bool,
    pub comment: bool,
}

/// The frames, one a line. The script takes from it where each one is, what it shows and what is above it, and follows it
/// as it changes. The pins come last in each.
pub fn frame_list(lang: Language, items: &[FrameItem], may: May) -> Html {
    html! {
        ul.frame-list.items {
            @for item in items {
                li id={ "frame-" (item.id) } data-frame=(item.id) data-version=(item.version) data-document=(item.document) data-place=(item.place)
                  data-x=(item.area.x) data-y=(item.area.y) data-width=(item.area.width) data-height=(item.area.height) {
                    (frame_bar(lang, item, may))
                    (pins(lang, &item.pins))
                }
            }
        }
    }
}

const BUBBLE: &str = "M2.5 3h11v8h-6l-3 2.5V11h-2z";
/// One with a plus in it.
const COMMENT: &str = "M2.5 3h11v8h-6l-3 2.5V11h-2zM8 5v4M6 7h4";
/// One with a tick.
const RESOLVED: &str = "M2.5 3h11v8h-6l-3 2.5V11h-2zM6 7l1.5 1.5L10.5 5.5";

fn sign(outline: &str) -> Html {
    html! { svg viewBox="0 0 16 16" aria-hidden="true" { path d=(outline) {} } }
}

/// Shows what was resolved, too. There only where something was.
fn resolved_button(lang: Language, words: bool) -> Html {
    let name = say!(lang, canvas::show_resolved);
    html! {
        button.quiet type="button" data-act="resolved" aria-label=(name) title=(name) aria-pressed="false" {
            (sign(RESOLVED)) @if words { (name) }
        }
    }
}

/// What is above a frame. Its buttons work with the script alone, and show only then.
fn frame_bar(lang: Language, item: &FrameItem, may: May) -> Html {
    let button = |act: &str, name: String, hint: &str, outline: &str| {
        html! {
            button.quiet type="button" data-act=(act) aria-label=(name) title=[(!hint.is_empty()).then_some(hint)] {
                (sign(outline))
            }
        }
    };
    let title = item.title;
    let arrows = say!(lang, canvas::drag_or_arrows);
    html! {
        a.frame-title href=(item.href) dir="auto" { (title) }
        span.frame-version { (say!(lang, canvas::version_short, number = item.version)) }
        @if item.open_comments > 0 {
            @let open = say!(lang, canvas::open_comments, count = item.open_comments);
            a.frame-open href={ (item.href) "#comments" } aria-label=(open) title=(open) { (sign(BUBBLE)) (item.open_comments) }
        }
        span.frame-by { (item.by.avatar(lang)) (item.by.name()) }
        span.frame-acts {
            @if may.comment { (button("comment", say!(lang, canvas::comment_on, title = title), "", COMMENT)) }
            @if may.place {
                (button("move", say!(lang, canvas::move_frame, title = title), arrows, "M8 1.5v13M1.5 8h13M6 3.5l2-2 2 2M6 12.5l2 2 2-2M3.5 6l-2 2 2 2M12.5 6l2 2-2 2"))
            }
            (button("use", say!(lang, canvas::use_frame, title = title), "", "M4 2.5l8.5 5-3.8 1L6.5 12z"))
            (button("fill", say!(lang, canvas::fill_window, title = title), "", "M2.5 6v-3.5H6M10 2.5h3.5V6M13.5 10v3.5H10M6 13.5H2.5V10"))
            (button("back", say!(lang, canvas::back).to_owned(), "", "M3.5 3.5l9 9M12.5 3.5l-9 9"))
        }
        @if may.place {
            (button("size", say!(lang, canvas::resize_frame, title = title), arrows, "M13 5l-8 8M13 10l-3 3"))
        }
        span.frame-using { (say!(lang, canvas::in_use)) }
        span.frame-stopped { (say!(lang, canvas::was_stopped)) }
    }
}

/// A frame on a page of its own: live without the script too.
pub fn one_frame(lang: Language, item: &FrameItem) -> Html {
    html! {
        div.frame.alone data-alone=(item.id) data-version=(item.version) data-document=(item.document) data-width=(item.area.width) data-height=(item.area.height) {
            div.frame-bar { (frame_bar(lang, item, May::default())) }
            div.frame-body {
                iframe src=(item.document) title=(item.title) sandbox=(SANDBOX) {}
            }
        }
        p.show-resolved { (resolved_button(lang, true)) }
    }
}

/// Ids of the surface's parts. What the script looks for, it knows by the same.
const HOW: &str = "canvas:how";
const PLACE: &str = "canvas:place";

pub struct Surface<'a> {
    pub name: &'a str,
    pub csrf: &'a str,
    pub may_comment: bool,
}

/// Where the script puts the frames, and what moves around on it.
pub fn surface(lang: Language, surface: &Surface) -> Html {
    let hint = say!(lang, canvas::how_to_move_around);
    let button = |act: &str, name: &str, key: &str, sign: Html| {
        html! {
            button type="button" data-act=(act) aria-label=(name) title={ (name) " (" (key) ")" } aria-keyshortcuts=(key) { (sign) }
        }
    };
    html! {
        div.canvas {
            div.surface tabindex="0" role="group" aria-label=(say!(lang, canvas::surface_of, name = surface.name)) aria-describedby=(HOW) {
                div.world {}
            }
            p.canvas-said hidden {}
            div.canvas-tools {
                span.canvas-how #(HOW) { (hint) }
                @if surface.may_comment {
                    @let name = say!(lang, canvas::comment_mode);
                    button type="button" data-act="comment" aria-label=(name) title=(say!(lang, canvas::comment_mode_hint)) aria-keyshortcuts="C" aria-pressed="false" { (sign(COMMENT)) span { (name) } }
                }
                (resolved_button(lang, false))
                (button("out", say!(lang, canvas::zoom_out), "-", html! { "−" }))
                (button("full", say!(lang, canvas::full_size), "1", html! { span.zoom { "100%" } }))
                (button("in", say!(lang, canvas::zoom_in), "+", html! { "+" }))
                (button("all", say!(lang, canvas::see_all), "0", html! {
                    svg viewBox="0 0 16 16" aria-hidden="true" { path d="M2.5 5.5v-3h3M10.5 2.5h3v3M13.5 10.5v3h-3M5.5 13.5h-3v-3M5.5 6h5v4h-5z" {} }
                }))
            }
            // What says where a frame was put (`place` in web/canvas).
            form #(PLACE) hidden data-failed=(say!(lang, canvas::not_saved)) { (csrf_field(surface.csrf)) }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let by = |who| Author {
        who,
        href: Some("#".into()),
    };
    let frame = |id, title, who, (x, y, width, height), version| FrameItem {
        id,
        title,
        href: "#".into(),
        document: String::new(),
        place: String::new(),
        area: Area {
            x,
            y,
            width,
            height,
        },
        version,
        by: by(who),
        open_comments: 2,
        pins: Vec::new(),
    };
    let item = |id, name, frames, open_comments, minutes| CanvasItem {
        id,
        name,
        href: "#".into(),
        frames,
        open_comments,
        at: ago(minutes),
    };
    let screens = [
        frame(
            "a",
            say!(lang, design::load_report),
            Who::Agent("codex-api"),
            (0, 0, 900, 560),
            3,
        ),
        frame(
            "b",
            say!(lang, design::architecture),
            Who::Human("Ana Lima"),
            (980, 0, 420, 560),
            1,
        ),
    ];
    vec![
        (
            say!(lang, design::list_canvases),
            html! {
                (assets(true))
                (canvas_list(lang, &[
                    item("a", say!(lang, design::load_report), 6, 2, 12),
                    item("b", say!(lang, design::loose_ideas), 1, 0, 1600),
                ]))
            },
        ),
        (
            say!(lang, design::canvas_with_frames),
            html! {
                div.canvas-sample {
                    (frame_list(lang, &screens, May { place: true, comment: true }))
                    (surface(lang, &Surface { name: say!(lang, design::load_report), csrf: "", may_comment: true }))
                    (talk(lang, None))
                }
            },
        ),
    ]
}
