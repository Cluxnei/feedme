//! How the instance is used: numbers with their change, tables of them, and one small chart for each measure.

use maud::{Html, html};

use super::{Sample, tag};
use crate::Language;
use crate::texts::say;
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
            words: lang.number(count),
            change: Some(change),
        }
    }
}

fn change_words(lang: Language, change: Change) -> String {
    match change {
        Change::Percent(0) => say!(lang, overview::the_same).into(),
        Change::Percent(percent) => {
            // Before all of it, since Turkish has its percent sign first. Isolated, it stays there from right to left too.
            let sign = if percent > 0 { "+" } else { "-" };
            let number = lang.number(percent.abs());
            let size = say!(lang, overview::percent, number = number);
            match lang.direction() {
                "rtl" => format!("\u{2066}{sign}{size}\u{2069}"),
                _ => format!("{sign}{size}"),
            }
        }
        Change::Before(before) => {
            say!(lang, overview::before, count = before)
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

/// The heading of a column.
#[derive(Clone)]
pub struct Head<'a> {
    pub words: &'a str,
    /// Where the same table is with the most of this first, and whether it is already.
    pub sort: Option<(String, bool)>,
    /// Its link was just followed: it takes the focus, which was on it. One for a page.
    pub focus: bool,
}

impl<'a> From<&'a str> for Head<'a> {
    fn from(words: &'a str) -> Self {
        Self {
            words,
            sort: None,
            focus: false,
        }
    }
}

/// The same frame as the table of usage. `title` names it for who does not see it. `heads` are words, or a `Head` each.
pub fn numbers_table<'a>(
    lang: Language,
    title: &str,
    heads: &[impl Into<Head<'a>> + Clone],
    rows: &[(About, Vec<Cell>)],
) -> Html {
    html! {
        div.usage tabindex="0" role="region" aria-label=(title) {
            table {
                thead { tr {
                    @for (at, head) in heads.iter().enumerate() {
                        @let Head { words, sort, focus } = head.clone().into();
                        @let sorted = sort.as_ref().is_some_and(|(_, sorted)| *sorted);
                        th.number[at > 0] scope="col" aria-sort=[sorted.then_some("descending")] {
                            @if let Some((href, _)) = &sort { a href=(href) autofocus[focus] { (words) } } @else { (words) }
                        }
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
                                    (number(lang, cell))
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// What a bar is about: a day, or from one to another.
#[derive(Clone, Copy)]
pub struct Days {
    pub first: Timestamp,
    pub last: Timestamp,
}

impl From<Timestamp> for Days {
    fn from(day: Timestamp) -> Self {
        Self {
            first: day,
            last: day,
        }
    }
}

impl Days {
    pub fn words(self, lang: Language) -> String {
        let (first, last) = (self.first.date(lang), self.last.date(lang));
        match first == last {
            true => first,
            false => say!(lang, overview::from_day_to_day, first = first, last = last),
        }
    }

    /// What a chart says under its bars, for the highest bar.
    fn at_most(self, lang: Language, most: i64) -> String {
        let most = lang.number(most);
        let (first, last) = (self.first.date(lang), self.last.date(lang));
        match first == last {
            true => say!(lang, overview::at_most, number = most, day = first),
            false => say!(
                lang,
                overview::at_most_between,
                number = most,
                first = first,
                last = last
            ),
        }
    }
}

/// A measure: its number, large, with what it is of and its change; a bar for each day; and other numbers of it.
pub struct Figure<'a> {
    pub title: &'a str,
    pub now: Cell,
    pub of: &'a str,
    pub days: &'a [(Days, i64)],
    pub more: Vec<(&'a str, Cell)>,
}

fn number(lang: Language, cell: &Cell) -> Html {
    html! {
        (cell.words)
        @if let Some(change) = cell.change { " " small.change { (change_words(lang, change)) } }
    }
}

/// The bars of a chart, and what they show in words under them, which is in their label too.
fn bars(lang: Language, title: &str, days: &[(Days, i64)]) -> Html {
    const WIDTH: usize = 8;
    const HEIGHT: i64 = 40;
    let most = days.iter().map(|(_, count)| *count).max().unwrap_or(0);
    let peak = days.iter().find(|(_, count)| *count == most && most > 0);
    let label = match peak {
        Some((day, _)) => day.at_most(lang, most),
        None => say!(lang, overview::nothing_on_these_days).into(),
    };
    html! {
        svg viewBox={ "0 0 " (days.len() * WIDTH) " " (HEIGHT) } preserveAspectRatio="none" role="img"
            aria-label=(say!(lang, overview::chart_label, title = title, summary = label)) {
            @for (at, (day, count)) in days.iter().enumerate() {
                // Never so low that it looks like none.
                @let height = if *count == 0 { 0 } else { (count * HEIGHT / most).max(1) };
                g {
                    title { (say!(lang, overview::day_and_number, day = day.words(lang), number = lang.number(*count))) }
                    rect.hit x=(at * WIDTH) y="0" width=(WIDTH) height=(HEIGHT) {}
                    rect x=(at * WIDTH + 1) y=(HEIGHT - height) width=(WIDTH - 2) height=(height) {}
                }
            }
        }
        p.hint { (label) }
    }
}

/// A chart alone, without the numbers of a `Figure`.
pub fn days_chart(lang: Language, title: &str, days: &[(Days, i64)]) -> Html {
    html! {
        figure.days {
            figcaption { (title) }
            (bars(lang, title, days))
        }
    }
}

/// A bar for each day, or for as many as it is given together, in one colour: there is one measure to a chart. What it
/// shows is in its label too, and the days are in a table beside it.
pub fn figure(lang: Language, figure: &Figure) -> Html {
    let title = figure.title;
    html! {
        figure.days {
            figcaption { (title) }
            p.figure {
                b { (figure.now.words) } " "
                span { (figure.of) }
                @if let Some(change) = figure.now.change { " " span.change { (change_words(lang, change)) } }
            }
            (bars(lang, title, figure.days))
            dl { @for (name, cell) in &figure.more { div { dt { (name) } dd { (number(lang, cell)) } } } }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let days: Vec<_> = [3, 5, 4, 0, 1, 8, 6]
        .into_iter()
        .enumerate()
        .map(|(at, count)| {
            (
                Timestamp(1_797_379_200_000 + at as i64 * 86_400_000).into(),
                count,
            )
        })
        .collect();
    let row = |name: &str, tag, calls, change, refused, before| {
        let about = About {
            tag: Some(tag),
            name: operation_name(name),
        };
        let cells = vec![
            Cell::count(lang, calls, change),
            Cell::count(lang, refused, before),
            Cell::words(say!(lang, overview::under_milliseconds, number = 20)),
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
    let title = say!(lang, overview::mcp_and_cli);
    let heads = [
        say!(lang, overview::what),
        say!(lang, overview::calls),
        say!(lang, overview::refused),
        say!(lang, overview::half_took),
    ];
    vec![
        (
            say!(lang, design::numbers_with_change),
            numbers_table(lang, title, &heads, &rows),
        ),
        (
            say!(lang, design::chart_of_days),
            html! { div.charts { (figure(lang, &Figure {
                title: say!(lang, overview::active_agents),
                now: Cell::count(lang, 11, Change::Percent(22)),
                of: say!(lang, overview::in_seven_days),
                days: &days,
                more: vec![
                    (say!(lang, overview::today), Cell::words("6")),
                    (say!(lang, overview::new_in_period), Cell::count(lang, 2, Change::Before(1))),
                ],
            })) } },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_of_a_change_is_before_all_of_it() {
        for (lang, more, less) in [
            (Language::English, "+12%", "-1,234%"),
            (Language::Turkish, "+%12", "-%1.234"),
            (Language::French, "+12\u{a0}%", "-1\u{202f}234\u{a0}%"),
            (
                Language::Arabic,
                "\u{2066}+\u{2068}12\u{2069}%\u{2069}",
                "\u{2066}-\u{2068}1,234\u{2069}%\u{2069}",
            ),
        ] {
            assert_eq!(change_words(lang, Change::Percent(12)), more);
            assert_eq!(change_words(lang, Change::Percent(-1234)), less);
        }
    }
}
