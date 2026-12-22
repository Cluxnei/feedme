use maud::{Html, html};

use super::{Sample, Who, avatar, markdown, relative_time, shell::csrf_field};
use crate::Language;
use crate::time::Timestamp;

/// `body` is rendered already: its links to pages need a lookup.
pub fn comment(
    lang: Language,
    id: &str,
    who: Who,
    body: Html,
    at: Timestamp,
    edited: bool,
) -> Html {
    html! {
        article.comment id={ "comment-" (id) } {
            (avatar(lang, who))
            div {
                header { strong { (who.name()) } " " (relative_time(lang, at)) @if edited { span.muted { (lang.pick(" · edited", " · editado")) } } }
                (body)
            }
        }
    }
}

/// Posts `body` to `action`. Keep it out of live regions.
pub fn comment_form(lang: Language, action: &str, csrf: &str) -> Html {
    html! {
        form.comment-form method="post" action=(action) {
            (csrf_field(csrf))
            textarea name="body" rows="3" maxlength="20000" required aria-label=(lang.pick("Comment", "Comentário"))
                     placeholder=(lang.pick("Write a comment (markdown)", "Escreva um comentário (markdown)")) {}
            button.primary { (lang.pick("Comment", "Comentar")) }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    vec![(
        lang.pick("Comment", "Comentário"),
        html! {
            (comment(lang, "1", Who::Human("Ana Lima"), markdown(lang.pick("Can it count per address **and** per user?", "Dá para contar por endereço **e** por usuário?")), ago(12), false))
            (comment(lang, "2", Who::Agent("codex-api"), markdown(lang.pick(
                "Yes. This is how `throttle.rs` does it:\n\n- 5 per user and address\n- 30 per address",
                "Sim. Ficou assim em `throttle.rs`:\n\n- 5 por usuário e endereço\n- 30 por endereço",
            )), ago(4), true))
            (comment_form(lang, "#", ""))
        },
    )]
}
