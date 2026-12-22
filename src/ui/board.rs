//! Board column and card.

use maud::{Html, html};

use super::{Author, Sample, Status, Who, avatar, relative_time, sign_of_life, status, tag};
use crate::Language;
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
    /// `by` was working on it and stopped giving signs, and nobody took over.
    pub silent: bool,
    /// Who holds it or went silent, or else who it is assigned to.
    pub by: Option<Author<'a>>,
    pub comments: usize,
    /// The last change, or the last sign of life of who is `Working`.
    pub at: Timestamp,
}

/// The title's link covers the card, so that all of it opens it, except what the stylesheet puts
/// above. The accent border says somebody is working on the card right now.
pub fn card(lang: Language, card: &Card) -> Html {
    let working = matches!(card.status, Status::Working);
    html! {
        article id={ "card-" (card.id) } class={ "card" @if working { " working" } } {
            a.card-title href=(card.href) { span.key { (card.key) } " " (card.title) }
            @if card.priority.is_some() || !card.labels.is_empty() {
                div.row {
                    @if let Some(words) = card.priority { (priority(lang, words, true)) }
                    @for label in card.labels { (tag(label)) }
                }
            }
            div.card-foot {
                (state(lang, card))
                span.card-when {
                    @if card.comments > 0 { (comment_count(lang, card.comments)) }
                    @if working { (sign_of_life(lang, card.at)) } @else { (relative_time(lang, card.at)) }
                }
            }
        }
    }
}

/// The state in words, or, when an agent holds the card or went silent on it, which one.
fn state(lang: Language, card: &Card) -> Html {
    let Some(Author { who, href }) = &card.by else {
        return status(lang, card.status);
    };
    let name = who.name();
    let (class, label, words) = match card.status {
        Status::Working => (
            "working",
            lang.pick(
                format!("{name} (agent), in progress"),
                format!("{name} (agente), em andamento"),
            ),
            name.to_owned(),
        ),
        _ if card.silent => {
            let words = lang.pick(
                format!("{name} went silent"),
                format!("{name} ficou sem sinal"),
            );
            ("open", words.clone(), words)
        }
        _ => {
            return html! {
                a.who href=[href.as_ref()] { (avatar(lang, *who)) }
                (status(lang, card.status))
            };
        }
    };
    html! {
        a.who href=[href.as_ref()] aria-label=(label) {
            (avatar(lang, *who))
            span class={ "status " (class) } { (words) }
        }
        // Silence alone would hide that the card waits for another one.
        @if card.silent && !matches!(card.status, Status::Open) { (status(lang, card.status)) }
    }
}

/// A balloon and a number: words would not fit beside the rest of the foot.
fn comment_count(lang: Language, count: usize) -> Html {
    let label = match count {
        1 => lang.pick("1 comment", "1 comentário").to_owned(),
        _ => format!("{count} {}", lang.pick("comments", "comentários")),
    };
    html! {
        span role="img" aria-label=(label) title=(label) {
            svg viewBox="0 0 16 16" aria-hidden="true" { path d="M2 3h12v8H7.5L4.5 14v-3H2z" {} }
            (count)
        }
    }
}

pub fn priority(lang: Language, words: &str, high: bool) -> Html {
    html! {
        @if high { span.priority title=(lang.pick("Priority", "Prioridade")) { "↑ " (words) } }
        @else { span.muted { (lang.pick(html! { (words) " priority" }, html! { "prioridade " (words) })) } }
    }
}

/// Columns, side by side. On a narrow screen they scroll sideways, one at a time. By its id, live
/// updates keep how far it is scrolled.
pub fn board(lang: Language, columns: Html) -> Html {
    html! { div.board #columns tabindex="0" role="region" aria-label=(lang.pick("Board columns", "Colunas do board")) { (columns) } }
}

pub fn column(id: &str, name: &str, count: usize, cards: Html) -> Html {
    html! {
        section.column id={ "column-" (id) } aria-label=(name) {
            h2 { (name) span.count { (count) } }
            div.cards { (cards) }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let by = |who| {
        Some(Author {
            who,
            href: Some("#".into()),
        })
    };
    let base = Card {
        id: "1",
        key: "FM-1",
        title: lang.pick(
            "Limit login attempts per address",
            "Limitar tentativas de login por endereço",
        ),
        href: "#card-1",
        labels: &["api", lang.pick("security", "segurança")],
        priority: Some(lang.pick("high", "alta")),
        status: Status::Working,
        silent: false,
        by: by(Who::Working("codex-api")),
        comments: 2,
        at: ago(3),
    };
    let blocked = Card {
        id: "2",
        key: "FM-2",
        title: lang.pick(
            "Publish the Docker image with each version",
            "Publicar a imagem Docker a cada versão",
        ),
        href: "#card-2",
        labels: &["infra"],
        priority: None,
        status: Status::Blocked,
        silent: false,
        by: by(Who::Human("Ana Lima")),
        comments: 0,
        at: ago(200),
    };
    let open = Card {
        id: "3",
        key: "FM-3",
        title: lang.pick(
            "Export a wiki page as markdown",
            "Exportar uma página da wiki em markdown",
        ),
        href: "#card-3",
        labels: &[],
        priority: None,
        status: Status::Open,
        silent: true,
        by: by(Who::Agent("gemini-qa")),
        comments: 0,
        at: ago(3000),
    };
    let done = Card {
        id: "4",
        key: "FM-4",
        title: lang.pick(
            "Database schema and migrations",
            "Esquema do banco e migrações",
        ),
        href: "#card-4",
        labels: &["infra"],
        priority: None,
        status: Status::Done,
        silent: false,
        by: by(Who::Agent("claude-base")),
        comments: 5,
        at: ago(9000),
    };
    vec![(
        lang.pick("Board column and card", "Coluna do board e card"),
        board(
            lang,
            html! {
                (column("todo", lang.pick("To do", "A fazer"), 1, card(lang, &open)))
                (column("doing", lang.pick("In progress", "Em andamento"), 2, html! { (card(lang, &base)) (card(lang, &blocked)) }))
                (column("done", lang.pick("Done", "Feito"), 1, card(lang, &done)))
            },
        ),
    )]
}
