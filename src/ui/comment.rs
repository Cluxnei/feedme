use maud::{Html, html};

use super::{Author, Sample, Who, form::refusal, markdown, relative_time, shell::csrf_field};
use crate::Language;
use crate::time::Timestamp;

/// `body` is rendered already: its links to pages need a lookup.
pub fn comment(
    lang: Language,
    id: &str,
    by: &Author,
    body: Html,
    at: Timestamp,
    edited: bool,
) -> Html {
    html! {
        article.comment id={ "comment-" (id) } {
            (by.avatar(lang))
            div {
                header { strong { (by.name()) } " " (relative_time(lang, at)) @if edited { span.muted { (lang.pick(" · edited", " · editado")) } } }
                (body)
            }
        }
    }
}

/// Posts `body` and `images`, of up to `max_file` bytes each, to `action`. Keep it out of live regions.
/// assets/live.js also takes images that are pasted or dropped, and says before sending when they are
/// too much, or when there is neither text nor image: without it, the server says so.
///
/// `refused` is why the one before was not posted, and its text, which is not lost.
pub fn comment_form(
    lang: Language,
    action: &str,
    csrf: &str,
    max_file: u64,
    refused: Option<(&str, &str)>,
) -> Html {
    let mb = max_file / (1024 * 1024);
    let all = 4 * mb;
    html! {
        form.comment-form method="post" action=(action) enctype="multipart/form-data" {
            (csrf_field(csrf))
            @if let Some((message, _)) = refused { (refusal(message)) }
            textarea name="body" rows="3" maxlength="20000" aria-label=(lang.pick("Comment", "Comentário"))
                     placeholder=(lang.pick("Write a comment (markdown)", "Escreva um comentário (markdown)")) { @if let Some((_, text)) = refused { (text) } }
            label {
                (lang.pick(
                    "Images: choose, paste or drop them",
                    "Imagens: escolha, cole ou arraste para cá",
                ))
                input type="file" name="images" multiple accept="image/png,image/jpeg,image/webp,image/gif"
                      data-max=(max_file)
                      data-too-large=(lang.pick(
                          format!("Each image can have up to {mb} MB, and all of them {all} MB."),
                          format!("Cada imagem pode ter até {mb} MB, e todas juntas {all} MB."),
                      ));
            }
            button.primary { (lang.pick("Comment", "Comentar")) }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let by = |who| Author {
        who,
        href: Some("#".into()),
    };
    vec![(
        lang.pick("Comment", "Comentário"),
        html! {
            (comment(lang, "1", &by(Who::Human("Ana Lima")), markdown(lang.pick("Can it count per address **and** per user?", "Dá para contar por endereço **e** por usuário?")), ago(12), false))
            (comment(lang, "2", &by(Who::Agent("codex-api")), markdown(lang.pick(
                "Yes. This is how `throttle.rs` does it:\n\n- 5 per user and address\n- 30 per address",
                "Sim. Ficou assim em `throttle.rs`:\n\n- 5 por usuário e endereço\n- 30 por endereço",
            )), ago(4), true))
            (comment_form(lang, "#", "", 10 * 1024 * 1024, None))
        },
    )]
}
