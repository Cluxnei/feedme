use maud::{Html, html};

use super::{Sample, Who, avatar, relative_time};
use crate::Language;
use crate::time::Timestamp;

/// One line of the feed: who, what they did (`what` continues the sentence), when.
pub fn activity_item(lang: Language, event_id: i64, who: Who, what: Html, at: Timestamp) -> Html {
    html! {
        li.activity id={ "event-" (event_id) } {
            (avatar(lang, who))
            p { strong { (who.name()) } " " (what) }
            (relative_time(lang, at))
        }
    }
}

pub fn activity_list(items: Html) -> Html {
    html! { ol.activity-list { (items) } }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    vec![(
        lang.pick("Activity", "Atividade"),
        activity_list(html! {
            (activity_item(lang, 3, Who::Agent("codex-api"), lang.pick(
                html! { "moved " a href="#" { "Limit login attempts" } " to " em { "In progress" } },
                html! { "moveu " a href="#" { "Limitar tentativas de login" } " para " em { "Em andamento" } },
            ), ago(1)))
            (activity_item(lang, 2, Who::Human("Ana Lima"), lang.pick(
                html! { "commented on " a href="#" { "Publish the Docker image" } },
                html! { "comentou em " a href="#" { "Publicar a imagem Docker" } },
            ), ago(42)))
            (activity_item(lang, 1, Who::System, lang.pick(
                html! { "added " em { "Rui Costa" } " as viewer" },
                html! { "adicionou " em { "Rui Costa" } " como leitor" },
            ), ago(1500)))
        }),
    )]
}
