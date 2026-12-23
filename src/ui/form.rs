//! Forms that manage something: a panel for each subject, with a form in it, its fields, and why it
//! was refused. They post and load a page again, so they work without a script. Keep them out of live
//! regions.

use maud::{Html, html};

use super::{Sample, shell::csrf_field, tag};
use crate::Language;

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
    let name = lang.pick("Name", "Nome");
    let review = lang.pick("In review", "Em revisão");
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
        lang.pick("Settings forms", "Formulários de configuração"),
        html! {
            (panel(
                lang.pick("New column", "Nova coluna"),
                Some(lang.pick("It can be moved later.", "Dá para mudar de lugar depois.")),
                sample(None, html! {
                    (field(name, None, name_input(None, review, 60)))
                    (field(
                        lang.pick("Kind", "Tipo"),
                        Some(lang.pick("It never changes.", "Não muda depois.")),
                        select("kind", "doing", &[
                            ("todo", lang.pick("To do", "A fazer")),
                            ("doing", lang.pick("In progress", "Em andamento")),
                        ]),
                    ))
                    (submit("", lang.pick("Create", "Criar"), true))
                }),
            ))
            (panel(lang.pick("List with actions", "Lista com ações"), None, html! {
                ul.items {
                    li {
                        (sample(None, html! {
                            div.row {
                                (name_input(Some(name), review, 60))
                                (submit("", lang.pick("Rename", "Renomear"), false))
                                div.row.end {
                                    (tag(lang.pick("in progress", "em andamento")))
                                    (arrow("", "↑", lang.pick("Move up", "Subir"), false))
                                    (arrow("", "↓", lang.pick("Move down", "Descer"), true))
                                }
                            }
                        }))
                    }
                }
            }))
            p.error { (lang.pick(
                "The column has 3 cards. Ask an agent to move them, then delete it.",
                "A coluna tem 3 cards. Peça a um agente para movê-los e depois exclua.",
            )) }
            // `focused_note`, also without the focus.
            p.note { (lang.pick("The token was revoked.", "O token foi revogado.")) }
        },
    )]
}
