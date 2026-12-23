//! Who uses the instance how much: numbers in a table, and in words what is out of the ordinary.

use maud::{Html, html};

use super::{Sample, tag};
use crate::Language;
use crate::texts::say;

pub struct Usage<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    /// None for what cannot be opened, as an address.
    pub href: Option<String>,
    pub suspended: bool,
    /// What is out of the ordinary, in words. Empty if nothing is.
    pub unusual: Vec<&'a str>,
    pub requests: i64,
    pub writes: i64,
    pub refused: i64,
    pub limited: i64,
    /// Bytes now, and how many more than before.
    pub storage: Option<(i64, i64)>,
}

pub fn usage_table(lang: Language, rows: &[Usage]) -> Html {
    let numbers = [
        say!(lang, admin::requests),
        say!(lang, admin::changes),
        say!(lang, admin::refused_logins),
        say!(lang, admin::limits_reached),
        say!(lang, admin::storage),
        say!(lang, admin::growth),
    ];
    html! {
        div.usage tabindex="0" role="region" aria-label=(say!(lang, admin::usage)) {
            table {
                thead { tr {
                    th scope="col" { (say!(lang, admin::who)) }
                    @for title in numbers { th.number scope="col" { (title) } }
                } }
                tbody {
                    @for row in rows {
                        tr {
                            th scope="row" {
                                div.row {
                                    @match &row.href { Some(href) => a href=(href) { (row.name) }, None => (row.name) }
                                    (tag(row.kind))
                                    @if row.suspended { (tag(say!(lang, admin::tag_suspended))) }
                                }
                                @if !row.unusual.is_empty() { p.unusual { (row.unusual.join(", ")) } }
                            }
                            @for count in [row.requests, row.writes, row.refused, row.limited] {
                                td.number { (lang.number(count)) }
                            }
                            td.number { @if let Some((bytes, _)) = row.storage { (size(lang, bytes)) } }
                            td.number { @if let Some((_, more)) = row.storage { @if more > 0 { "+" } (size(lang, more)) } }
                        }
                    }
                }
            }
        }
    }
}

/// `1.5 MB`, or `1,5 MB`
pub(super) fn size(lang: Language, bytes: i64) -> String {
    let (mut value, mut unit) = (bytes as f64, 0);
    while value.abs() >= 1024.0 && unit < 3 {
        (value, unit) = (value / 1024.0, unit + 1);
    }
    let number = lang.decimal(value);
    match unit {
        0 => say!(lang, common::bytes, number = bytes),
        1 => say!(lang, common::kilobytes, number = number),
        2 => say!(lang, common::megabytes, number = number),
        _ => say!(lang, common::gigabytes, number = number),
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let rows = [
        Usage {
            kind: say!(lang, design::agent),
            name: "promo/blaster",
            href: Some("#".into()),
            suspended: false,
            unusual: vec![
                say!(lang, design::reached_limit),
                say!(lang, design::far_more_changes_than_usual),
            ],
            requests: 18_240,
            writes: 6_105,
            refused: 0,
            limited: 312,
            storage: None,
        },
        Usage {
            kind: "workspace",
            name: "bookshop",
            href: Some("#".into()),
            suspended: false,
            unusual: Vec::new(),
            requests: 940,
            writes: 121,
            refused: 0,
            limited: 0,
            storage: Some((1_572_864, 20_480)),
        },
    ];
    vec![(say!(lang, design::usage), usage_table(lang, &rows))]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_as_the_reader_does() {
        let (en, pt) = (Language::English, Language::Portuguese);
        for (count, words) in [
            (0, "0"),
            (999, "999"),
            (1000, "1,000"),
            (-1234567, "-1,234,567"),
        ] {
            assert_eq!(en.number(count), words);
        }
        assert_eq!(pt.number(12345), "12.345");
        assert_eq!(size(en, 1023), "1023\u{a0}B");
        assert_eq!(size(en, 1_572_864), "1.5\u{a0}MB");
        assert_eq!(size(pt, -1_572_864), "-1,5\u{a0}MB");
    }
}
