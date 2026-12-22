//! Board column and card.

use maud::{Html, html};

use super::{Sample, Status, Who, avatar, relative_time, status, tag};
use crate::time::Timestamp;

pub struct Card<'a> {
    pub id: &'a str,
    pub key: &'a str,
    pub title: &'a str,
    pub href: &'a str,
    pub labels: &'a [&'a str],
    /// In words, and only when it asks for attention.
    pub priority: Option<&'a str>,
    /// `Working` only under an active claim.
    pub status: Status,
    /// The agent working on it stopped giving signs, and nobody took over.
    pub expired: bool,
    /// Who holds it, or else who it is assigned to.
    pub assignee: Option<Who<'a>>,
    pub comments: usize,
    pub updated_at: Timestamp,
}

/// The accent border says somebody is working on the card right now.
pub fn card(card: &Card) -> Html {
    let working = matches!(card.status, Status::Working);
    html! {
        article id={ "card-" (card.id) } class={ "card" @if working { " working" } } {
            a.card-title href=(card.href) { span.key { (card.key) } " " (card.title) }
            @if card.priority.is_some() || !card.labels.is_empty() {
                div.row {
                    @if let Some(words) = card.priority { (priority(words, true)) }
                    @for label in card.labels { (tag(label)) }
                }
            }
            div.card-foot {
                @if let Some(who) = card.assignee { (avatar(who)) }
                (status(card.status))
                @if card.expired { span { "· claim expirado" } }
                span.card-when {
                    @if card.comments > 0 { (comment_count(card.comments)) }
                    (relative_time(card.updated_at))
                }
            }
        }
    }
}

/// A balloon and a number: words would not fit beside the rest of the foot.
fn comment_count(count: usize) -> Html {
    let label = match count {
        1 => "1 comentário".to_owned(),
        _ => format!("{count} comentários"),
    };
    html! {
        span role="img" aria-label=(label) title=(label) {
            svg viewBox="0 0 16 16" aria-hidden="true" { path d="M2 3h12v8H7.5L4.5 14v-3H2z" {} }
            (count)
        }
    }
}

pub fn priority(words: &str, high: bool) -> Html {
    html! {
        @if high { span.priority title="Prioridade" { "↑ " (words) } }
        @else { span.muted { "prioridade " (words) } }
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
        key: "FM-1",
        title: "Limitar tentativas de login por endereço",
        href: "#card-1",
        labels: &["api", "segurança"],
        priority: Some("alta"),
        status: Status::Working,
        expired: false,
        assignee: Some(Who::Agent("codex-api")),
        comments: 2,
        updated_at: ago(3),
    };
    let blocked = Card {
        id: "2",
        key: "FM-2",
        title: "Publicar a imagem Docker a cada versão",
        href: "#card-2",
        labels: &["infra"],
        priority: None,
        status: Status::Blocked,
        expired: false,
        assignee: Some(Who::Human("Ana Lima")),
        comments: 0,
        updated_at: ago(200),
    };
    let open = Card {
        id: "3",
        key: "FM-3",
        title: "Exportar uma página da wiki em markdown",
        href: "#card-3",
        labels: &[],
        priority: None,
        status: Status::Open,
        expired: true,
        assignee: None,
        comments: 0,
        updated_at: ago(3000),
    };
    let done = Card {
        id: "4",
        key: "FM-4",
        title: "Esquema do banco e migrações",
        href: "#card-4",
        labels: &["infra"],
        priority: None,
        status: Status::Done,
        expired: false,
        assignee: Some(Who::Agent("claude-base")),
        comments: 5,
        updated_at: ago(9000),
    };
    vec![(
        "Coluna do board e card",
        board(html! {
            (column("todo", "A fazer", 1, card(&open)))
            (column("doing", "Em andamento", 2, html! { (card(&base)) (card(&blocked)) }))
            (column("done", "Feito", 1, card(&done)))
        }),
    )]
}
