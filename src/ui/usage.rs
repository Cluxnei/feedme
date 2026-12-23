//! Who uses the instance how much: numbers in a table, and in words what is out of the ordinary.

use maud::{Html, html};

use super::{Sample, tag};
use crate::Language;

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
        lang.pick("Requests", "Pedidos"),
        lang.pick("Changes", "Mudanças"),
        lang.pick("Refused logins", "Logins recusados"),
        lang.pick("Limits reached", "Limites atingidos"),
        lang.pick("Storage", "Espaço"),
        lang.pick("Growth", "Crescimento"),
    ];
    html! {
        div.usage tabindex="0" role="region" aria-label=(lang.pick("Usage", "Uso")) {
            table {
                thead { tr {
                    th scope="col" { (lang.pick("Who", "Quem")) }
                    @for title in numbers { th.number scope="col" { (title) } }
                } }
                tbody {
                    @for row in rows {
                        tr {
                            th scope="row" {
                                div.row {
                                    @match &row.href { Some(href) => a href=(href) { (row.name) }, None => (row.name) }
                                    (tag(row.kind))
                                    @if row.suspended { (tag(lang.pick("suspended", "suspenso"))) }
                                }
                                @if !row.unusual.is_empty() { p.unusual { (row.unusual.join(", ")) } }
                            }
                            @for count in [row.requests, row.writes, row.refused, row.limited] {
                                td.number { (grouped(lang, count)) }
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

/// `12,345`, or `12.345`
pub(super) fn grouped(lang: Language, count: i64) -> String {
    let digits = count.unsigned_abs().to_string();
    let mut words = String::new();
    if count < 0 {
        words.push('-');
    }
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            words.push(lang.pick(',', '.'));
        }
        words.push(digit);
    }
    words
}

/// `1.5 MB`, or `1,5 MB`
pub(super) fn size(lang: Language, bytes: i64) -> String {
    let (mut value, mut unit) = (bytes as f64, "B");
    for next in ["KB", "MB", "GB"] {
        if value.abs() < 1024.0 {
            break;
        }
        (value, unit) = (value / 1024.0, next);
    }
    if unit == "B" {
        return format!("{bytes} B");
    }
    let words = format!("{value:.1} {unit}");
    lang.pick(words.clone(), words.replace('.', ","))
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let rows = [
        Usage {
            kind: lang.pick("agent", "agente"),
            name: "promo/blaster",
            href: Some("#".into()),
            suspended: false,
            unusual: vec![
                lang.pick("reached a limit", "atingiu um limite"),
                lang.pick(
                    "far more changes than usual",
                    "muito mais mudanças do que o normal",
                ),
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
    vec![(lang.pick("Usage", "Uso"), usage_table(lang, &rows))]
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
            assert_eq!(grouped(en, count), words);
        }
        assert_eq!(grouped(pt, 12345), "12.345");
        assert_eq!(size(en, 1023), "1023 B");
        assert_eq!(size(en, 1_572_864), "1.5 MB");
        assert_eq!(size(pt, -1_572_864), "-1,5 MB");
    }
}
