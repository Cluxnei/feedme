//! Board column and card.

use maud::{Html, html};

use super::{Sample, Status, Who, avatar, relative_time, status, tag};
use crate::time::Timestamp;

pub struct Card<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub href: &'a str,
    pub labels: &'a [&'a str],
    /// Shown only when it asks for attention.
    pub high_priority: bool,
    pub status: Status,
    pub assignee: Option<Who<'a>>,
    pub comments: usize,
    pub updated_at: Timestamp,
}

/// The accent border says somebody is working on the card right now.
pub fn card(card: &Card) -> Html {
    let working = matches!(card.status, Status::Working);
    html! {
        article id={ "card-" (card.id) } class={ "card" @if working { " working" } } {
            a.card-title href=(card.href) { (card.title) }
            @if card.high_priority || !card.labels.is_empty() {
                div.row {
                    @if card.high_priority { span.priority { "↑ alta" } }
                    @for label in card.labels { (tag(label)) }
                }
            }
            div.card-foot {
                @if let Some(who) = card.assignee { (avatar(who)) }
                (status(card.status))
                span.spacer {}
                @if card.comments > 0 {
                    span title="Comentários" { (card.comments) " com." }
                }
                (relative_time(card.updated_at))
            }
        }
    }
}

/// Columns, side by side. On a narrow screen they scroll sideways, one at a time.
pub fn board(columns: Html) -> Html {
    html! { div.board tabindex="0" role="region" aria-label="Colunas do board" { (columns) } }
}

pub fn column(id: &str, name: &str, count: usize, cards: Html) -> Html {
    html! {
        section.column id={ "column-" (id) } aria-label=(name) {
            h2 { (name) span.count { (count) } }
            div.cards { (cards) }
        }
    }
}

pub fn samples() -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let base = Card {
        id: "1",
        title: "Limitar tentativas de login por endereço",
        href: "#card-1",
        labels: &["api", "segurança"],
        high_priority: true,
        status: Status::Working,
        assignee: Some(Who::Agent("codex-api")),
        comments: 2,
        updated_at: ago(3),
    };
    let blocked = Card {
        id: "2",
        title: "Publicar a imagem Docker a cada versão",
        href: "#card-2",
        labels: &["infra"],
        high_priority: false,
        status: Status::Blocked,
        assignee: Some(Who::Human("Ana Lima")),
        comments: 0,
        updated_at: ago(200),
    };
    let open = Card {
        id: "3",
        title: "Exportar uma página da wiki em markdown",
        href: "#card-3",
        labels: &[],
        high_priority: false,
        status: Status::Open,
        assignee: None,
        comments: 0,
        updated_at: ago(3000),
    };
    let done = Card {
        id: "4",
        title: "Esquema do banco e migrações",
        href: "#card-4",
        labels: &["infra"],
        high_priority: false,
        status: Status::Done,
        assignee: Some(Who::Agent("claude-base")),
        comments: 5,
        updated_at: ago(9000),
    };
    vec![(
        "Coluna do board e card",
        board(html! {
            (column("todo", "A fazer", 1, card(&open)))
            (column("doing", "Fazendo", 2, html! { (card(&base)) (card(&blocked)) }))
            (column("done", "Feito", 1, card(&done)))
        }),
    )]
}
