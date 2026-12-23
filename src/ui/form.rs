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

pub struct Form<'a> {
    /// Where it posts to. The page there also answers a GET, for who reloads after a refusal.
    pub to: &'a str,
    pub csrf: &'a str,
    /// Why what was sent was refused, and what to do. The page opens on it.
    pub error: Option<&'a str>,
}

pub fn form(form: &Form, content: Html) -> Html {
    html! {
        form.form method="post" action=(form.to) {
            (csrf_field(form.csrf))
            @if let Some(message) = form.error { (refusal(message)) }
            (content)
        }
    }
}

/// Takes the focus, so that it is read out, and in sight however long the page is.
pub fn refusal(message: &str) -> Html {
    html! { p.error role="alert" tabindex="-1" autofocus { (message) } }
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
pub fn name_input(label: Option<&str>, value: &str, max: usize) -> Html {
    name_input_with(label, value, max, false)
}

/// `name_input`, which takes the focus when the name in it was just saved: that says so, and keeps the place.
pub fn name_input_with(label: Option<&str>, value: &str, max: usize, focus: bool) -> Html {
    html! {
        input name="name" value=(value) required maxlength=(max) autocomplete="off" aria-label=[label]
            autofocus[focus];
    }
}

/// A line of text that is not a name.
pub fn text_input(name: &str, value: &str, max: usize, required: bool) -> Html {
    html! {
        input name=(name) value=(value) required[required] maxlength=(max) autocomplete="off";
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
    let sample = |error: Option<&str>, content: Html| {
        let to = Form {
            to: "#",
            csrf: "",
            error,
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
                sample(None, html! {
                    (field(name, None, name_input(None, review, 60)))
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
                        (sample(None, html! {
                            div.row {
                                (name_input(Some(name), review, 60))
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
