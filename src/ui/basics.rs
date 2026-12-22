//! Tag, status, relative time and empty state.

use maud::{Html, html};

use super::Sample;
use crate::Language;
use crate::time::Timestamp;

pub fn tag(label: &str) -> Html {
    html! { span.tag { (label) } }
}

#[derive(Clone, Copy)]
pub enum Status {
    Open,
    Working,
    Blocked,
    Done,
}

/// The state is in the words and in the dot's shape, not only in its colour.
pub fn status(lang: Language, status: Status) -> Html {
    let (class, label) = match status {
        Status::Open => ("open", lang.pick("open", "aberto")),
        Status::Working => ("working", lang.pick("in progress", "em andamento")),
        Status::Blocked => ("blocked", lang.pick("blocked", "bloqueado")),
        Status::Done => ("done", lang.pick("done", "concluído")),
    };
    html! { span class={ "status " (class) } { (label) } }
}

/// A card linked to what the page shows. `archived` ones keep their state.
pub struct CardLink<'a> {
    pub key: &'a str,
    pub title: &'a str,
    pub href: &'a str,
    pub done: bool,
    pub archived: bool,
}

pub fn card_link(lang: Language, card: &CardLink) -> Html {
    html! {
        li.row {
            (status(lang, if card.done { Status::Done } else { Status::Open }))
            a href=(card.href) { (card.key) " " (card.title) }
            @if card.archived { (tag(lang.pick("archived", "arquivado"))) }
        }
    }
}

pub fn page_link(lang: Language, title: &str, href: &str, archived: bool) -> Html {
    html! {
        li.row {
            a href=(href) { (title) }
            @if archived { (tag(lang.pick("archived", "arquivada"))) }
        }
    }
}

/// `5 min ago`, with the full date on hover. The script keeps it current.
pub fn relative_time(lang: Language, at: Timestamp) -> Html {
    let words = ago(lang, Timestamp::now().0 - at.0).unwrap_or_else(|| at.date(lang));
    html! {
        time datetime=(at.rfc3339()) title=(at.absolute(lang)) { (words) }
    }
}

/// When an agent last said that it is still working. The words are read out, or are on hover.
pub fn sign_of_life(lang: Language, at: Timestamp) -> Html {
    let words = ago(lang, Timestamp::now().0 - at.0).unwrap_or_else(|| at.date(lang));
    let label = lang.pick("Last sign of life", "Último sinal de vida");
    html! {
        span.unseen { (label) " " }
        time datetime=(at.rfc3339()) title={ (label) ": " (at.absolute(lang)) } { (words) }
    }
}

/// How long ago, in words: under a minute, then in minutes, hours and days, with the number for
/// `{}`. The only copy: `layout::document` hands it to assets/live.js.
pub(super) fn ago_words(lang: Language) -> [&'static str; 4] {
    lang.pick(
        ["now", "{} min ago", "{} h ago", "{} d ago"],
        ["agora", "há {} min", "há {} h", "há {} d"],
    )
}

/// None past a week: a date says more by then. assets/live.js counts the same way.
fn ago(lang: Language, milliseconds: i64) -> Option<String> {
    let minutes = milliseconds / 60_000;
    let [now, some_minutes, hours, days] = ago_words(lang);
    let (words, number) = match minutes {
        ..1 => (now, 0),
        1..60 => (some_minutes, minutes),
        60..1440 => (hours, minutes / 60),
        1440..10_080 => (days, minutes / 1440),
        _ => return None,
    };
    Some(words.replace("{}", &number.to_string()))
}

pub fn empty_state(title: &str, text: Html) -> Html {
    html! {
        div.empty {
            p.empty-title { (title) }
            p { (text) }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| relative_time(lang, Timestamp::now().plus_seconds(-60 * minutes));
    vec![
        (
            lang.pick("Tag", "Etiqueta"),
            html! { div.row { (tag("api")) (tag("infra")) (tag("bug")) } },
        ),
        (
            lang.pick("Status", "Estado"),
            html! {
                div.row {
                    (status(lang, Status::Open)) (status(lang, Status::Working))
                    (status(lang, Status::Blocked)) (status(lang, Status::Done))
                }
            },
        ),
        (
            lang.pick("Linked cards and pages", "Cards e páginas ligados"),
            html! {
                ul.links {
                    (card_link(lang, &CardLink {
                        key: "FM-3",
                        title: lang.pick("Export a wiki page as markdown", "Exportar uma página da wiki em markdown"),
                        href: "#",
                        done: false,
                        archived: false,
                    }))
                    (card_link(lang, &CardLink {
                        key: "FM-4",
                        title: lang.pick("Database schema and migrations", "Esquema do banco e migrações"),
                        href: "#",
                        done: true,
                        archived: true,
                    }))
                    (page_link(lang, lang.pick("Load report", "Relatório de carga"), "#", false))
                    (page_link(lang, lang.pick("Old plan", "Plano antigo"), "#", true))
                }
            },
        ),
        (
            lang.pick("Relative time", "Tempo relativo"),
            html! { div.row { (ago(0)) (ago(5)) (ago(130)) (ago(4000)) (ago(60_000)) } },
        ),
        (
            lang.pick("Empty state", "Estado vazio"),
            empty_state(
                lang.pick("Nothing here yet", "Nada por aqui ainda"),
                html! {
                    (lang.pick(
                        "What agents create appears here, without reloading the page.",
                        "O que os agentes criarem aparece aqui, sem recarregar a página.",
                    ))
                },
            ),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::ago;
    use crate::Language::{English, Portuguese};

    #[test]
    fn wording() {
        const MINUTE: i64 = 60_000;
        for (minutes, english, portuguese) in [
            (-3, "now", "agora"),
            (0, "now", "agora"),
            (59, "59 min ago", "há 59 min"),
            (60, "1 h ago", "há 1 h"),
            (1440, "1 d ago", "há 1 d"),
        ] {
            assert_eq!(ago(English, minutes * MINUTE).unwrap(), english);
            assert_eq!(ago(Portuguese, minutes * MINUTE).unwrap(), portuguese);
        }
        assert_eq!(ago(English, 10_080 * MINUTE), None);
    }
}
