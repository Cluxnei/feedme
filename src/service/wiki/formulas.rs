//! Which `$…$` in a text are formulas. The parser takes any two that could be a pair, and people write prices:
//! `Costs $5 (R$ 25)`. When in doubt it is text, since a formula can also be written as `$$…$$` or a `math` block.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::ops::Range;

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};

/// Each pass settles at least half of what is left in anything that people write.
const PASSES: usize = 20;

/// A text whose `$` that open no formula are escaped, so that the parser reads what is after them as it is.
pub struct Escaped<'a> {
    pub text: Cow<'a, str>,
    /// Where in `text` something was put, in order.
    added: Vec<usize>,
}

impl Escaped<'_> {
    /// The place in the original of one in `text`.
    pub fn original(&self, at: usize) -> usize {
        at - self.added.partition_point(|&added| added < at)
    }
}

/// What the parser is given wherever markdown is read: the page, its outline, the search, the links and the
/// mentions have to find the same.
pub fn escaped(source: &str, options: Options) -> Escaped<'_> {
    let mut money = BTreeSet::new();
    let mut found = Escaped {
        text: source.into(),
        added: Vec::new(),
    };
    if source.bytes().filter(|&b| b == b'$').nth(1).is_none() {
        return found;
    }
    for _ in 0..PASSES {
        let before = money.len();
        for range in rejected(&found.text, options) {
            let closes = range.end - 1;
            // It could still open one, but not after a letter or a digit.
            if touches(found.text[..closes].chars().next_back()) {
                money.insert(found.original(closes));
            }
            money.insert(found.original(range.start));
        }
        if money.len() == before {
            break;
        }
        let mut text = String::with_capacity(source.len() + money.len());
        let mut done = 0;
        for &at in &money {
            text += &source[done..at];
            text.push('\\');
            done = at;
        }
        text += &source[done..];
        found = Escaped {
            text: text.into(),
            added: money.iter().enumerate().map(|(i, at)| at + i).collect(),
        };
    }
    found
}

/// The pairs of `$` that are no formula.
fn rejected(text: &str, options: Options) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    // The name of a page is taken as it is written, with whatever would be put in it.
    let mut name_ends = 0;
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Link { link_type, .. } | Tag::Image { link_type, .. })
                if matches!(link_type, LinkType::WikiLink { .. }) =>
            {
                name_ends = range.end
            }
            Event::InlineMath(latex)
                if range.start >= name_ends
                    && !is_formula(&text[..range.start], &latex, &text[range.end..]) =>
            {
                found.push(range);
            }
            _ => {}
        }
    }
    found
}

fn touches(c: Option<char>) -> bool {
    c.is_some_and(char::is_alphanumeric)
}

/// Whether what is between two `$` is a formula, by what it says and what is around it.
fn is_formula(before: &str, latex: &str, after: &str) -> bool {
    // `$5-$10` and `$HOME/bin:$PATH`.
    if touches(before.chars().next_back()) || touches(after.chars().next()) {
        return false;
    }
    let plain = without_commands(latex);
    // Words of any language but English, which are looked for below, and other currencies.
    if plain.chars().any(|c| is_foreign(c) || is_currency(c)) {
        return false;
    }
    let price = latex
        .trim_start_matches(['-', '+', '−', '~', '≈', '.'])
        .starts_with(char::is_numeric);
    if ends_in_currency(&plain, price, after) {
        return false;
    }
    let words = words(&plain);
    if price {
        let opened = plain.matches(['(', '（']).count();
        let closed = plain.matches([')', '）']).count();
        return words.is_empty() && opened == closed && !has_short_word(&plain);
    }
    // `$HOME and then PATH$`
    !words
        .windows(2)
        .any(|two| plain[two[0].end..two[1].start].trim().is_empty())
}

/// The formula with a `\` in place of each command and what it is given, and of what is above or below a line.
fn without_commands(latex: &str) -> String {
    let mut plain = String::new();
    let mut rest = latex;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if !matches!(c, '\\' | '_' | '^') {
            plain.push(c);
            continue;
        }
        plain.push('\\');
        if c == '\\' {
            let name = rest.len()
                - rest
                    .trim_start_matches(|c: char| c.is_ascii_alphabetic())
                    .len();
            // `\\` and `\,` have no name.
            let sign = rest.chars().next().map_or(0, char::len_utf8);
            rest = &rest[if name > 0 { name } else { sign }..];
            if name == 0 {
                continue;
            }
        }
        while rest.starts_with('{') {
            let mut depth = 0;
            let end = rest.char_indices().find(|&(_, c)| {
                depth += i32::from(c == '{') - i32::from(c == '}');
                depth == 0
            });
            rest = end.map_or("", |(at, _)| &rest[at + 1..]);
        }
    }
    plain
}

/// No letter of a formula: these are Latin without accents, Greek, or made for mathematics.
fn is_foreign(c: char) -> bool {
    c.is_alphabetic()
        && !matches!(c, 'a'..='z' | 'A'..='Z' | '\u{370}'..='\u{3ff}' | '\u{2100}'..='\u{214f}'
            | '\u{1d400}'..='\u{1d7ff}')
}

fn is_currency(c: char) -> bool {
    matches!(
        c,
        '£' | '¥' | '¢' | '฿' | '\u{20a0}'..='\u{20cf}' | '￥' | '￡' | '￦'
    )
}

/// `5 (R` and then `$ 25`: the second `$` is of another price.
fn ends_in_currency(plain: &str, price: bool, after: &str) -> bool {
    let rest = plain.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let code = &plain[rest.len()..];
    if code.is_empty()
        || rest.trim().is_empty()
        || touches(rest.chars().next_back())
        || rest.ends_with('\\')
    {
        return false;
    }
    let known = [
        "us", "au", "ca", "nz", "hk", "sg", "nt", "mx", "rd", "tt", "bz", "ar", "cl",
    ];
    let known = known.contains(&code.to_ascii_lowercase().as_str());
    // `**R$** 25`
    let amount = after
        .trim_start_matches(|c: char| c.is_whitespace() || "*_~-−".contains(c))
        .starts_with(char::is_numeric);
    let is_code = code.len() <= 3 && code.bytes().all(|b| b.is_ascii_uppercase());
    if price {
        known || (amount && (is_code || code == "r"))
    } else {
        amount && is_code && !plain.contains(['\\', '=', '+', '*', '/', '<', '>'])
    }
}

/// Where the words are: two letters or more, and not the product of two that `ab + c` begins with.
fn words(plain: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(start) = plain[at..].find(|c: char| c.is_ascii_alphabetic()) {
        let start = at + start;
        let rest = &plain[start..];
        let length = rest.find(|c: char| !c.is_ascii_alphabetic());
        let end = start + length.unwrap_or(rest.len());
        at = end;
        let (before, after) = (&plain[..start], &plain[end..]);
        let alone = !before.ends_with(|c: char| c.is_alphanumeric() || c == '\\')
            && !after.starts_with(|c: char| c.is_alphanumeric() || c == '\\');
        let sign = |c: char| "=+-*/<>|\\{}".contains(c);
        let product = end - start == 2
            && (before.trim_end().ends_with(sign) || after.trim_start().starts_with(sign));
        if end - start >= 2 && alone && !product {
            found.push(start..end);
        }
    }
    found
}

/// `3 a 4`: from one price to another, in the languages that have a word of one letter for it.
fn has_short_word(plain: &str) -> bool {
    let pieces: Vec<&str> = plain.split_whitespace().collect();
    pieces.windows(3).any(|three| {
        let letter = three[1].len() == 1 && three[1].starts_with(|c: char| c.is_ascii_alphabetic());
        letter && three[0].ends_with(char::is_numeric) && three[2].starts_with(char::is_numeric)
    })
}

#[cfg(test)]
mod tests {
    use pulldown_cmark::{Event, Parser};

    use super::escaped;
    use crate::service::wiki::text::OPTIONS;

    fn formulas(source: &str) -> Vec<String> {
        let read = escaped(source, OPTIONS);
        Parser::new_ext(&read.text, OPTIONS)
            .filter_map(|event| match event {
                Event::InlineMath(latex) => Some(latex.into_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn prices_are_no_formulas() {
        for source in [
            "Costs $5 (R$ 25)",
            "De $5 a US$ 10",
            "$100 em vez de R$ 500",
            "Economize $3.\nO plano custa US$ 5",
            "Save $3.\nThe plan is US$ 5 a month",
            "from $5-$10",
            "$5 and $10",
            "$5/$10",
            "$5=R$ 25",
            "$5 = r$ 25",
            "$1 ≈ R$ 5,40",
            "**$5** (**R$ 25**)",
            "**$5 (R$** 25)",
            "$5 (25 R$)",
            "$5 (US$\u{a0}4)",
            "Cuesta $500 y en MX$ 900",
            "$900 o CLP$ 800",
            "C$ 7, $5 or A$ 8",
            "$20k, ou 100k em R$",
            "$1.5M/€1.4M (R$ 8M)",
            "$5 a month, or 50$ a year",
            "de $3 a 4$",
            "$3 e 4$",
            "$5 (about 5€, or 30$)",
            "$5 oder 4 €, HK$ 40",
            "$5, soit 7 CA$",
            "$5 (約 NT$ 160)",
            "$100から HK$ 780",
            "от $5 до 10$",
            "من $5 إلى 10$",
            "$5 से 10$ तक",
            "$5–US$ 10",
            "$-5 to US$ 5",
            "$HOME/bin:$PATH",
            "Set $HOME and then the PATH$.",
            "$PATH, R$ 5",
        ] {
            assert_eq!(formulas(source), [""; 0], "{source}");
        }
    }

    #[test]
    fn formulas_are_formulas() {
        for (source, found) in [
            ("$2^n$", vec!["2^n"]),
            ("$n$ and $m$", vec!["n", "m"]),
            (r"$5 \times 3$", vec![r"5 \times 3"]),
            ("$x$ 10 times", vec!["x"]),
            ("$R$ 10 times, $C$ 5", vec!["R", "C"]),
            ("$2x + 3$ 4 times", vec!["2x + 3"]),
            ("$2 ab + c$", vec!["2 ab + c"]),
            ("$100$", vec!["100"]),
            ("$5 - 3$", vec!["5 - 3"]),
            ("$2(a+b)$", vec!["2(a+b)"]),
            ("$V = I R$ 10", vec!["V = I R"]),
            (r"$2\pi r$", vec![r"2\pi r"]),
            (r"$\pi R$ 3", vec![r"\pi R"]),
            (r"$x \in \R$ 3", vec![r"x \in \R"]),
            (r"$2 \sin x + 10 \log n$", vec![r"2 \sin x + 10 \log n"]),
            (r"$5 \text{ if it is so}$", vec![r"5 \text{ if it is so}"]),
            (r"$1 + x_{\text{on time}}$", vec![r"1 + x_{\text{on time}}"]),
            (
                r"$3 \begin{matrix} a \end{matrix}$",
                vec![r"3 \begin{matrix} a \end{matrix}"],
            ),
            ("$α + β$", vec!["α + β"]),
            ("$[0, 1)$", vec!["[0, 1)"]),
            ("**$n$**, ($m$).", vec!["n", "m"]),
            // Beside money.
            ("$5 and $n$", vec!["n"]),
            ("Costs $5 (R$ 25) for $n$ of them", vec!["n"]),
            ("$n$ of them for $5 (R$ 25)", vec!["n"]),
            ("$5-$10 for $x^2$, US$ 3 for $y$", vec!["x^2", "y"]),
        ] {
            assert_eq!(formulas(source), found, "{source}");
        }
    }

    #[test]
    fn what_was_put_in_a_text_moves_no_place() {
        let source = "É $5 (R$ 25)\n\n## B $5-$10\n\nc";
        let read = escaped(source, OPTIONS);
        assert!(read.text.len() > source.len());
        for (at, piece) in
            [("É", 0), ("## B", 0), ("c", 0)].map(|(p, _)| (read.text.find(p).unwrap(), p))
        {
            assert!(source[read.original(at)..].starts_with(piece), "{piece}");
        }
        assert_eq!(read.original(read.text.len()), source.len());
    }

    /// Whatever a text is made of, it is read a few times and no more.
    #[test]
    fn a_text_of_nothing_but_prices_is_read_at_once() {
        for piece in ["$5-", "$5 (", "$a b", "$5 (R$ 25) ", "$x$y", "$x$ "] {
            let source = piece.repeat(100_000 / piece.len());
            let start = std::time::Instant::now();
            escaped(&source, OPTIONS);
            assert!(
                start.elapsed().as_secs() < 5,
                "{piece}: {:?}",
                start.elapsed()
            );
        }
    }
}
