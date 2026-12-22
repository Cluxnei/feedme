use maud::{Html, html};

use super::{Author, Sample, Who, form::refusal, markdown, relative_time, shell::csrf_field};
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
    /// Whether images were sent with it: those cannot be given back.
    pub lost_images: bool,
    /// Why it was not posted.
    pub refused: Option<&'a str>,
    /// The most bytes of an image that comes with it. None for a form that takes none.
    pub images: Option<u64>,
    /// When the comment was last edited, if it was: a draft made from an older text is let go.
    pub edited_at: Option<Timestamp>,
    /// For a comment that exists: the way back without changing it.
    pub cancel: Option<&'a str>,
}

/// Posts `body`, and `images` when it takes them, to `action`. Keep it out of live regions.
/// assets/live.js keeps what is being written in the browser, by author and action, and shows the notice
/// when it brings it back. It also takes images that are pasted or dropped, and says before sending
/// when they are too much, or when there is neither text nor image: without it, the server says so.
pub fn comment_form(lang: Language, form: &CommentForm) -> Html {
    let edits = form.cancel.is_some();
    // Hidden, it waits for a draft. Beside news of the images it has to be true: the text was not taken for
    // want of a session, and there is some.
    let text_back = !form.lost_images || (form.unsent && !form.text.trim().is_empty());
    html! {
        form.comment-form method="post" action=(form.action) data-edited=[form.edited_at.map(Timestamp::rfc3339)]
             enctype=[form.images.map(|_| "multipart/form-data")] {
            (csrf_field(form.csrf))
            input type="hidden" name="author" value=(form.author);
            p.notice role="status" hidden[!(form.unsent || form.lost_images)] {
                @if text_back {
                    (lang.pick(
                        "You left this page, or your session ended, before sending this. Here is what you had written.",
                        "Você saiu desta página, ou sua sessão terminou, antes de enviar. Aqui está o que você tinha escrito.",
                    ))
                }
                @if form.lost_images {
                    @if text_back { " " }
                    (lang.pick(
                        "The images you had chosen could not be kept: choose them again.",
                        "As imagens que você tinha escolhido não puderam ser guardadas: escolha de novo.",
                    ))
                }
            }
            @if let Some(message) = form.refused { (refusal(message)) }
            // With images, one alone is a comment: assets/live.js asks for text when there is none.
            textarea name="body" rows=(if edits { 10 } else { 3 }) maxlength="20000" required[form.images.is_none()]
                     autofocus[edits || form.unsent] aria-label=(lang.pick("Comment", "Comentário"))
                     placeholder=(lang.pick("Write a comment (markdown)", "Escreva um comentário (markdown)")) {
                // The parser drops a line break that comes first: let it be this one.
                "\n" (form.text)
            }
            @if let Some(max) = form.images { (image_field(lang, max)) }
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

/// The images of a comment, of up to `max` bytes each and four times that together.
fn image_field(lang: Language, max: u64) -> Html {
    let mb = max / (1024 * 1024);
    let all = 4 * mb;
    html! {
        label {
            (lang.pick(
                "Images: choose, paste or drop them",
                "Imagens: escolha, cole ou arraste para cá",
            ))
            input type="file" name="images" multiple accept="image/png,image/jpeg,image/webp,image/gif"
                  data-max=(max)
                  data-too-large=(lang.pick(
                      format!("Each image can have up to {mb} MB, and all of them {all} MB."),
                      format!("Cada imagem pode ter até {mb} MB, e todas juntas {all} MB."),
                  ));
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
        lost_images: false,
        refused: None,
        images: Some(10 * 1024 * 1024),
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
