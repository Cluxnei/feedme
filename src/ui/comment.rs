use maud::{Html, html};

use super::{Author, Sample, Who, markdown, relative_time, shell::csrf_field};
use crate::Language;
use crate::time::Timestamp;

/// `body` is rendered already: its links to pages need a lookup. `edit` is where its author corrects it.
pub fn comment(
    lang: Language,
    id: &str,
    by: &Author,
    body: Html,
    at: Timestamp,
    edited: bool,
    edit: Option<&str>,
) -> Html {
    html! {
        article.comment id={ "comment-" (id) } {
            (by.avatar(lang))
            div {
                header { strong { (by.name()) } " " (relative_time(lang, at)) @if edited { span.muted { (lang.pick(" · edited", " · editado")) } }
                    @if let Some(edit) = edit { " · " a href=(edit) { (lang.pick("Edit", "Editar")) } }
                }
                (body)
            }
        }
    }
}

pub struct CommentForm<'a> {
    pub action: &'a str,
    pub csrf: &'a str,
    /// The id of who is writing: the text is given back to nobody else.
    pub author: &'a str,
    pub text: &'a str,
    /// Whether `text` was sent already and could not be taken.
    pub unsent: bool,
    /// When the comment was last edited, if it was: a draft made from an older text is let go.
    pub edited_at: Option<Timestamp>,
    /// For a comment that exists: the way back without changing it.
    pub cancel: Option<&'a str>,
}

/// Posts `body` to `action`. Keep it out of live regions. assets/live.js keeps what is being written in
/// the browser, by author and action, and shows the notice when it brings it back.
pub fn comment_form(lang: Language, form: &CommentForm) -> Html {
    let edits = form.cancel.is_some();
    html! {
        form.comment-form method="post" action=(form.action) data-edited=[form.edited_at.map(Timestamp::rfc3339)] {
            (csrf_field(form.csrf))
            input type="hidden" name="author" value=(form.author);
            p.notice role="status" hidden[!form.unsent] {
                (lang.pick(
                    "You left this page, or your session ended, before sending this. Here is what you had written.",
                    "Você saiu desta página, ou sua sessão terminou, antes de enviar. Aqui está o que você tinha escrito.",
                ))
            }
            textarea name="body" rows=(if edits { 10 } else { 3 }) maxlength="20000" required
                     autofocus[edits || form.unsent] aria-label=(lang.pick("Comment", "Comentário"))
                     placeholder=(lang.pick("Write a comment (markdown)", "Escreva um comentário (markdown)")) {
                // The parser drops a line break that comes first: let it be this one.
                "\n" (form.text)
            }
            @if let Some(cancel) = form.cancel {
                div.row {
                    button.primary { (lang.pick("Save", "Salvar")) }
                    a href=(cancel) { (lang.pick("Cancel", "Cancelar")) }
                }
            } @else {
                button.primary { (lang.pick("Comment", "Comentar")) }
            }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let form = |unsent| CommentForm {
        action: "#",
        csrf: "",
        author: "",
        text: match unsent {
            true => lang.pick(
                "Per address too, please.",
                "Por endereço também, por favor.",
            ),
            false => "",
        },
        unsent,
        edited_at: None,
        cancel: None,
    };
    let by = |who| Author {
        who,
        href: Some("#".into()),
    };
    vec![(
        lang.pick("Comment", "Comentário"),
        html! {
            (comment(lang, "1", &by(Who::Human("Ana Lima")), markdown(lang.pick("Can it count per address **and** per user?", "Dá para contar por endereço **e** por usuário?")), ago(12), false, Some("#")))
            (comment(lang, "2", &by(Who::Agent("codex-api")), markdown(lang.pick(
                "Yes. This is how `throttle.rs` does it:\n\n- 5 per user and address\n- 30 per address",
                "Sim. Ficou assim em `throttle.rs`:\n\n- 5 por usuário e endereço\n- 30 por endereço",
            )), ago(4), true, None))
            (comment_form(lang, &form(false)))
            fieldset.bare disabled { (comment_form(lang, &form(true))) }
        },
    )]
}
