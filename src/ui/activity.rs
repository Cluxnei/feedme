use maud::{Html, html};

use super::{Sample, Who, avatar, relative_time};
use crate::time::Timestamp;

/// One line of the feed: who, what they did (`what` continues the sentence), when.
pub fn activity_item(event_id: i64, who: Who, what: Html, at: Timestamp) -> Html {
    html! {
        li.activity id={ "event-" (event_id) } {
            (avatar(who))
            p { strong { (who.name()) } " " (what) }
            (relative_time(at))
        }
    }
}

pub fn activity_list(items: Html) -> Html {
    html! { ol.activity-list { (items) } }
}

pub fn samples() -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    vec![(
        "Atividade",
        activity_list(html! {
            (activity_item(3, Who::Agent("codex-api"), html! { "moveu " a href="#" { "Limitar tentativas de login" } " para " em { "Fazendo" } }, ago(1)))
            (activity_item(2, Who::Human("Ana Lima"), html! { "comentou em " a href="#" { "Publicar a imagem Docker" } }, ago(42)))
            (activity_item(1, Who::System, html! { "adicionou " em { "Rui Costa" } " como leitor" }, ago(1500)))
        }),
    )]
}
