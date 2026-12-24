//! Forms that manage something: a panel for each subject, with a form in it, its fields, and why it
//! was refused. They post and load a page again, so they work without a script. Keep them out of live
//! regions.

use maud::{Html, html};

use super::{Sample, shell::csrf_field, tag};
use crate::Language;
use crate::texts::say;

/// A titled part of a page of settings.
pub fn panel(title: &str, hint: Option<&str>, content: Html) -> Html {
    html! {
        section.panel {
            h2 { (title) }
            @if let Some(hint) = hint { p.hint { (hint) } }
            (content)
        }
    }
}

/// Why what was sent was refused, and what to do.
#[derive(Clone, Copy)]
pub struct Refused<'a> {
    pub message: &'a str,
    /// The name of the field that it is about, if it is about one. The controls below that are handed the refusal
    /// know themselves in it, so that whoever is on the field hears what is wrong with it.
    pub field: Option<&'a str>,
}

const REFUSAL: &str = "refusal";

impl Refused<'_> {
    /// For `aria-describedby`: the id of the refusal, if it is about the field `name`. That field is `aria-invalid` too.
    pub fn about(refused: Option<Self>, name: &str) -> Option<&'static str> {
        let field = refused.and_then(|refused| refused.field);
        (field == Some(name)).then_some(REFUSAL)
    }
}

pub struct Form<'a> {
    /// Where it posts to. The page there also answers a GET, for who reloads after a refusal.
    pub to: &'a str,
    pub csrf: &'a str,
    /// The page opens on it. The control that it is about has to be handed it too.
    pub error: Option<Refused<'a>>,
}

pub fn form(form: &Form, content: Html) -> Html {
    html! {
        form.form method="post" action=(form.to) {
            (csrf_field(form.csrf))
            @if let Some(refused) = form.error { (refusal(refused.message)) }
            (content)
        }
    }
}

/// Takes the focus, so that it is read out, and in sight however long the page is. One for a page.
pub fn refusal(message: &str) -> Html {
    html! { p.error #(REFUSAL) role="alert" tabindex="-1" autofocus { (message) } }
}

/// Says what was just done, or what is about to be, where the person was: it takes the focus, so it is read
/// out, and the next Tab goes on from there. One for a page.
pub fn focused_note(message: Html) -> Html {
    html! { p.note role="status" tabindex="-1" autofocus { (message) } }
}

/// A label over its control, and a hint under it.
pub fn field(label: &str, hint: Option<&str>, control: Html) -> Html {
    html! {
        label.field {
            (label)
            (control)
            @if let Some(hint) = hint { span.hint { (hint) } }
        }
    }
}

/// A line for a name. `label` says it when there is no `field` around it.
pub fn name_input(label: Option<&str>, value: &str, max: usize, refused: Option<Refused>) -> Html {
    name_input_with(label, value, max, refused, false)
}

/// `name_input`, which takes the focus when the name in it was just saved: that says so, and keeps the place.
pub fn name_input_with(
    label: Option<&str>,
    value: &str,
    max: usize,
    refused: Option<Refused>,
    focus: bool,
) -> Html {
    let wrong = Refused::about(refused, "name");
    html! {
        input name="name" value=(value) required maxlength=(max) autocomplete="off" aria-label=[label]
            aria-invalid=[wrong.map(|_| "true")] aria-describedby=[wrong] autofocus[focus];
    }
}

/// A line of text that is not a name.
pub fn text_input(
    name: &str,
    value: &str,
    max: usize,
    required: bool,
    refused: Option<Refused>,
) -> Html {
    let wrong = Refused::about(refused, name);
    html! {
        input name=(name) value=(value) required[required] maxlength=(max) autocomplete="off"
            aria-invalid=[wrong.map(|_| "true")] aria-describedby=[wrong];
    }
}

/// A native select, whose `id` is its name for a label that is not around it. `options` are (value, words).
pub fn select(name: &str, chosen: &str, options: &[(&str, &str)]) -> Html {
    html! {
        select #(name) name=(name) {
            @for (value, words) in options {
                option value=(value) selected[*value == chosen] { (words) }
            }
        }
    }
}

/// Says what the form does, in the field `action`. A form with several does the first one on Enter.
pub fn submit(action: &str, words: &str, primary: bool) -> Html {
    html! { button.primary[primary] name="action" value=(action) { (words) } }
}

/// What one can do with one item of a list, beside its name.
pub struct Move<'a> {
    pub action: &'a str,
    pub arrow: &'a str,
    pub label: &'a str,
    pub possible: bool,
    /// It was just used: the keyboard stays on it.
    pub focus: bool,
}

/// An arrow that reorders. A button, so that a keyboard and a finger can both use it.
pub fn move_button(button: &Move) -> Html {
    html! {
        button.quiet name="action" value=(button.action) formnovalidate
            aria-label=(button.label) title=(button.label)
            disabled[!button.possible] autofocus[button.focus && button.possible] { (button.arrow) }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let sample = |content: Html| {
        let to = Form {
            to: "#",
            csrf: "",
            error: None,
        };
        // Without the focus that a refusal takes on a real page.
        html! { fieldset.bare disabled { (form(&to, content)) } }
    };
    let name = say!(lang, design::name);
    let review = say!(lang, design::in_review);
    let arrow = |action, arrow, label, possible| {
        move_button(&Move {
            action,
            arrow,
            label,
            possible,
            focus: false,
        })
    };
    vec![(
        say!(lang, design::settings_forms),
        html! {
            (panel(
                say!(lang, design::new_column),
                Some(say!(lang, design::can_moved_later)),
                sample(html! {
                    (field(name, None, name_input(None, review, 60, None)))
                    (field(
                        say!(lang, design::kind),
                        Some(say!(lang, design::never_changes)),
                        select("kind", "doing", &[
                            ("todo", say!(lang, design::to_do)),
                            ("doing", say!(lang, design::in_progress_2)),
                        ]),
                    ))
                    (submit("", say!(lang, design::create), true))
                }),
            ))
            (panel(say!(lang, design::list_with_actions), None, html! {
                ul.items {
                    li {
                        (sample(html! {
                            div.row {
                                (name_input(Some(name), review, 60, None))
                                (submit("", say!(lang, design::rename), false))
                                div.row.end {
                                    (tag(say!(lang, design::in_progress_3)))
                                    (arrow("", "↑", say!(lang, design::move_up), false))
                                    (arrow("", "↓", say!(lang, design::move_down), true))
                                }
                            }
                        }))
                    }
                }
            }))
            p.error { (say!(lang, design::column_has_3_cards_ask)) }
            // `focused_note`, also without the focus.
            p.note { (say!(lang, design::token_was_revoked)) }
        },
    )]
}
