use maud::{Html, html};

use super::{Author, Sample, Who, relative_time};
use crate::Language;
use crate::time::Timestamp;

/// One line of the feed: who, what they did (`what` continues the sentence), when. `quote` is what
/// they wrote, in short.
pub fn activity_item(
    lang: Language,
    event_id: i64,
    by: &Author,
    what: Html,
    quote: Option<&str>,
    at: Timestamp,
) -> Html {
    html! {
        li.activity id={ "event-" (event_id) } {
            (by.avatar(lang))
            div {
                p { strong { (by.name()) } " " (what) }
                @if let Some(quote) = quote { p.quote { (quote) } }
            }
            (relative_time(lang, at))
        }
    }
}

pub fn activity_list(items: Html) -> Html {
    html! { ol.activity-list { (items) } }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let by = |who| Author {
        who,
        href: Some("#".into()),
    };
    let system = Author {
        who: Who::System,
        href: None,
    };
    vec![(
        lang.pick("Activity", "Atividade"),
        activity_list(html! {
            (activity_item(lang, 3, &by(Who::Agent("codex-api")), lang.pick(
                html! { "moved " a href="#" { "Limit login attempts" } " to " em { "In progress" } },
                html! { "moveu " a href="#" { "Limitar tentativas de login" } " para " em { "Em andamento" } },
            ), None, ago(1)))
            (activity_item(lang, 2, &by(Who::Human("Ana Lima")), lang.pick(
                html! { "commented on " a href="#" { "Publish the Docker image" } },
                html! { "comentou em " a href="#" { "Publicar a imagem Docker" } },
            ), Some(lang.pick(
                "Can it be signed too? The release checklist asks for it.",
                "Dá para assinar também? A lista de verificação da versão pede.",
            )), ago(42)))
            (activity_item(lang, 1, &system, lang.pick(
                html! { "added " em { "Rui Costa" } " as viewer" },
                html! { "adicionou " em { "Rui Costa" } " como leitor" },
            ), None, ago(1500)))
        }),
    )]
}
