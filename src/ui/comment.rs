use maud::{Html, html};

use super::{Sample, Who, avatar, markdown, relative_time, shell::csrf_field};
use crate::time::Timestamp;

/// `body` is rendered already: its links to pages need a lookup.
pub fn comment(id: &str, who: Who, body: Html, at: Timestamp, edited: bool) -> Html {
    html! {
        article.comment id={ "comment-" (id) } {
            (avatar(who))
            div {
                header { strong { (who.name()) } " " (relative_time(at)) @if edited { span.muted { " · editado" } } }
                (body)
            }
        }
    }
}

/// Posts `body` to `action`. Keep it out of live regions.
pub fn comment_form(action: &str, csrf: &str) -> Html {
    html! {
        form.comment-form method="post" action=(action) {
            (csrf_field(csrf))
            textarea name="body" rows="3" maxlength="20000" required aria-label="Comentário"
                     placeholder="Escreva um comentário (markdown)" {}
            button.primary { "Comentar" }
        }
    }
}

pub fn samples() -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    vec![(
        "Comentário",
        html! {
            (comment("1", Who::Human("Ana Lima"), markdown("Dá para contar por endereço **e** por usuário?"), ago(12), false))
            (comment("2", Who::Agent("codex-api"), markdown("Sim. Ficou assim em `throttle.rs`:\n\n- 5 por usuário e endereço\n- 30 por endereço"), ago(4), true))
            (comment_form("#", ""))
        },
    )]
}
