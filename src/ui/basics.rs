//! Tag, status, relative time and empty state.

use maud::{Html, html};

use super::Sample;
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
pub fn status(status: Status) -> Html {
    let (class, label) = match status {
        Status::Open => ("open", "aberto"),
        Status::Working => ("working", "em andamento"),
        Status::Blocked => ("blocked", "bloqueado"),
        Status::Done => ("done", "concluído"),
    };
    html! { span class={ "status " (class) } { (label) } }
}

/// `há 5 min`, with the full date on hover. The script keeps it current with the same wording.
pub fn relative_time(at: Timestamp) -> Html {
    let words = ago(Timestamp::now().0 - at.0).unwrap_or_else(|| at.date());
    html! {
        time datetime=(at.rfc3339()) title=(at.absolute()) { (words) }
    }
}

/// None past a week: a date says more by then. Mirrored in assets/live.js.
fn ago(milliseconds: i64) -> Option<String> {
    let minutes = milliseconds / 60_000;
    match minutes {
        ..1 => Some("agora".into()),
        1..60 => Some(format!("há {minutes} min")),
        60..1440 => Some(format!("há {} h", minutes / 60)),
        1440..10_080 => Some(format!("há {} d", minutes / 1440)),
        _ => None,
    }
}

pub fn empty_state(title: &str, text: Html) -> Html {
    html! {
        div.empty {
            p.empty-title { (title) }
            p { (text) }
        }
    }
}

pub fn samples() -> Vec<Sample> {
    let ago = |minutes: i64| relative_time(Timestamp::now().plus_seconds(-60 * minutes));
    vec![
        (
            "Etiqueta",
            html! { div.row { (tag("api")) (tag("infra")) (tag("bug")) } },
        ),
        (
            "Estado",
            html! {
                div.row {
                    (status(Status::Open)) (status(Status::Working))
                    (status(Status::Blocked)) (status(Status::Done))
                }
            },
        ),
        (
            "Tempo relativo",
            html! { div.row { (ago(0)) (ago(5)) (ago(130)) (ago(4000)) (ago(60_000)) } },
        ),
        (
            "Estado vazio",
            empty_state(
                "Nada por aqui ainda",
                html! { "O que os agentes criarem aparece aqui, sem recarregar a página." },
            ),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::ago;

    #[test]
    fn wording() {
        const MINUTE: i64 = 60_000;
        let said = |minutes| ago(minutes * MINUTE).unwrap_or_default();
        assert_eq!(said(-3), "agora");
        assert_eq!(said(0), "agora");
        assert_eq!(said(59), "há 59 min");
        assert_eq!(said(60), "há 1 h");
        assert_eq!(said(1440), "há 1 d");
        assert_eq!(ago(10_080 * MINUTE), None);
    }
}
