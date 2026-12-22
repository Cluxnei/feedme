use maud::{Html, html};

use super::{Sample, Who, avatar, markdown, relative_time};
use crate::time::Timestamp;

pub fn comment(id: &str, who: Who, body: &str, at: Timestamp) -> Html {
    html! {
        article.comment id={ "comment-" (id) } {
            (avatar(who))
            div {
                header { strong { (who.name()) } " " (relative_time(at)) }
                (markdown(body))
            }
        }
    }
}

pub fn samples() -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    vec![(
        "Comentário",
        html! {
            (comment("1", Who::Human("Ana Lima"), "Dá para contar por endereço **e** por usuário?", ago(12)))
            (comment("2", Who::Agent("codex-api"), "Sim. Ficou assim em `throttle.rs`:\n\n- 5 por usuário e endereço\n- 30 por endereço", ago(4)))
        },
    )]
}
