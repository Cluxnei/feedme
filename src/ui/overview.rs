//! How the instance is used: numbers with their change, tables of them, and one small chart for each measure.

use maud::{Html, html};

use super::usage::grouped;
use super::{Sample, tag};
use crate::Language;
use crate::time::Timestamp;

/// How a number is beside the one of the period before.
#[derive(Clone, Copy)]
pub enum Change {
    /// In percent.
    Percent(i64),
    /// Too few for a percentage to say anything: how many there were.
    Before(i64),
    /// Nothing to compare with.
    Unknown,
}

pub struct Cell {
    pub words: String,
    pub change: Option<Change>,
}

impl Cell {
    pub fn words(words: impl Into<String>) -> Self {
        Self {
            words: words.into(),
            change: None,
        }
    }

    pub fn count(lang: Language, count: i64, change: Change) -> Self {
        Self {
            words: grouped(lang, count),
            change: Some(change),
        }
    }
}

fn change_words(lang: Language, change: Change) -> String {
    match change {
        Change::Percent(0) => lang.pick("the same", "igual").into(),
        Change::Percent(percent) => {
            let sign = if percent > 0 { "+" } else { "" };
            format!("{sign}{}%", grouped(lang, percent))
        }
        Change::Before(before) => {
            let before = grouped(lang, before);
            lang.pick(format!("{before} before"), format!("{before} antes"))
        }
        Change::Unknown => "—".into(),
    }
}

/// What a row is about: a tag, and a name that may lead somewhere.
pub struct About {
    pub tag: Option<&'static str>,
    pub name: Html,
}

/// The name of a tool, a command or a route, which breaks between its parts and not inside one.
pub fn operation_name(name: &str) -> Html {
    html! {
        code {
            @for part in name.split_inclusive(['_', ':', '/']) { (part) wbr; }
        }
    }
}

/// The same frame as the table of usage. `title` names it for who does not see it.
pub fn numbers_table(
    lang: Language,
    title: &str,
    heads: &[&str],
    rows: &[(About, Vec<Cell>)],
) -> Html {
    html! {
        div.usage tabindex="0" role="region" aria-label=(title) {
            table {
                thead { tr {
                    @for (at, head) in heads.iter().enumerate() {
                        th.number[at > 0] scope="col" { (head) }
                    }
                } }
                tbody {
                    @for (about, cells) in rows {
                        tr {
                            th scope="row" { div.row {
                                @if let Some(words) = about.tag { (tag(words)) }
                                (about.name)
                            } }
                            @for cell in cells {
                                td.number {
                                    (cell.words)
                                    @if let Some(change) = cell.change { small.change { (change_words(lang, change)) } }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A bar for each day, in one colour: there is one measure to a chart. What it shows is in its label too, and
/// the days are in a table beside it.
pub fn days_chart(lang: Language, title: &str, days: &[(Timestamp, i64)]) -> Html {
    const WIDTH: usize = 8;
    const HEIGHT: i64 = 40;
    let most = days.iter().map(|(_, count)| *count).max().unwrap_or(0);
    let peak = days.iter().find(|(_, count)| *count == most && most > 0);
    let label = match peak {
        Some((day, _)) => {
            let (day, most) = (day.date(lang), grouped(lang, most));
            lang.pick(
                format!("At most {most}, on {day}"),
                format!("No máximo {most}, em {day}"),
            )
        }
        None => lang
            .pick("Nothing on these days", "Nada nestes dias")
            .into(),
    };
    html! {
        figure.days {
            figcaption { strong { (title) } " " span { (label) } }
            svg viewBox={ "0 0 " (days.len() * WIDTH) " " (HEIGHT) } preserveAspectRatio="none" role="img"
                aria-label={ (title) ". " (label) } {
                @for (at, (day, count)) in days.iter().enumerate() {
                    // Never so low that it looks like none.
                    @let height = if *count == 0 { 0 } else { (count * HEIGHT / most).max(1) };
                    g {
                        title { (day.date(lang)) ": " (grouped(lang, *count)) }
                        rect.hit x=(at * WIDTH) y="0" width=(WIDTH) height=(HEIGHT) {}
                        rect x=(at * WIDTH + 1) y=(HEIGHT - height) width=(WIDTH - 2) height=(height) {}
                    }
                }
            }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let days: Vec<_> = [3, 5, 4, 0, 1, 8, 6]
        .into_iter()
        .enumerate()
        .map(|(at, count)| (Timestamp(1_797_379_200_000 + at as i64 * 86_400_000), count))
        .collect();
    let row = |name: &str, tag, calls, change, refused, before| {
        let about = About {
            tag: Some(tag),
            name: operation_name(name),
        };
        let cells = vec![
            Cell::count(lang, calls, change),
            Cell::count(lang, refused, before),
            Cell::words("< 20 ms"),
        ];
        (about, cells)
    };
    let rows = [
        row(
            "claim_card",
            "MCP",
            12_480,
            Change::Percent(18),
            341,
            Change::Percent(-7),
        ),
        row("card done", "CLI", 9, Change::Before(4), 1, Change::Unknown),
    ];
    let title = lang.pick("Tools and commands", "Ferramentas e comandos");
    let heads = [
        lang.pick("What", "O quê"),
        lang.pick("Calls", "Chamadas"),
        lang.pick("Refused", "Recusadas"),
        lang.pick("Half took", "Metade levou"),
    ];
    vec![
        (
            lang.pick("Numbers with their change", "Números com a mudança"),
            numbers_table(lang, title, &heads, &rows),
        ),
        (
            lang.pick("Days", "Dias"),
            days_chart(lang, lang.pick("Active agents", "Agentes ativos"), &days),
        ),
    ]
}
