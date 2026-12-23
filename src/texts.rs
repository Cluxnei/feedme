//! What the web UI says, in each language. The texts are in texts/*.toml, and build/texts.rs makes of them what is
//! included here. docs/translating.md is for who writes them.
//!
//! ```ignore
//! say!(lang, board::no_cards)                       // &'static str
//! say!(lang, board::working, name = agent)          // String: titles, labels, whatever is only text
//! say_html!(lang, wiki::moved, page = link, to = html! { em { (parent) } })                  // Html
//! say_html!(lang, wiki::old; current: |text| html! { a href=(url) { (text) } })              // <current>…</current>
//! ```
//!
//! A text that is not there, or a placeholder that it does not have, does not compile. One that nothing says is dead
//! code. `{count}` chooses between plurals, by the rules of the language, and the build puts the product's name in the place of `{product}`.

use std::fmt::Display;

use maud::{Html, html};

include!(concat!(env!("OUT_DIR"), "/texts.rs"));

struct Info {
    language: Language,
    code: &'static str,
    name: &'static str,
    right_to_left: bool,
    /// The forms that a text with `{count}` has, in this order.
    plurals: &'static [&'static str],
    /// Formats of `strftime`: a day, and with its time.
    date: &'static str,
    moment: &'static str,
    /// Between thousands, and before decimals.
    group: &'static str,
    decimal: &'static str,
}

impl Language {
    fn info(self) -> &'static Info {
        // In the order of the enum: both are written from the same list.
        let info = &INFO[self as usize];
        debug_assert_eq!(info.language, self);
        info
    }

    pub fn known() -> impl Iterator<Item = Self> {
        INFO.iter().map(|info| info.language)
    }

    /// Those that people can choose: the ones with all that is required. Debug builds have the made-up ones too.
    pub fn offered() -> impl Iterator<Item = Self> {
        let made_up = Self::known().filter(|language| language.is_made_up());
        OFFERED.iter().copied().chain(made_up)
    }

    /// Made from the English, to see what was forgotten: `en-XA` and `ar-XB`.
    pub fn is_made_up(self) -> bool {
        self.code().contains("-X")
    }

    /// The language's tag: in `<html lang>`, the cookie, the database and the API.
    pub fn code(self) -> &'static str {
        self.info().code
    }

    /// Its name, in itself.
    pub fn name(self) -> &'static str {
        self.info().name
    }

    /// For `<html dir>`.
    pub fn direction(self) -> &'static str {
        if self.info().right_to_left {
            "rtl"
        } else {
            "ltr"
        }
    }

    pub(crate) fn date(self) -> &'static str {
        self.info().date
    }

    pub(crate) fn moment(self) -> &'static str {
        self.info().moment
    }

    /// `12,345`, with what the language has in the place of the comma.
    pub fn number(self, number: i64) -> String {
        let digits = number.unsigned_abs().to_string();
        let mut words = String::from(if number < 0 { "-" } else { "" });
        for (at, digit) in digits.chars().enumerate() {
            if at > 0 && (digits.len() - at).is_multiple_of(3) {
                words += self.info().group;
            }
            words.push(digit);
        }
        words
    }

    /// `1.5`, the same way.
    pub fn decimal(self, number: f64) -> String {
        format!("{number:.1}").replace('.', self.info().decimal)
    }

    /// Which of the language's `plurals` is for this number, by the rules of CLDR. Whole numbers only, and without the
    /// form that Spanish, French, Italian and Portuguese have for millions.
    fn form(self, n: u64) -> usize {
        use Language as L;
        let (tens, hundreds) = (n % 10, n % 100);
        let few = (2..=4).contains(&tens) && !(12..=14).contains(&hundreds);
        match self {
            L::Polish => match n {
                1 => 0,
                _ if few => 1,
                _ => 2,
            },
            L::Russian | L::Ukrainian => match n {
                _ if tens == 1 && hundreds != 11 => 0,
                _ if few => 1,
                _ => 2,
            },
            L::Arabic => match n {
                0..=2 => n as usize,
                _ if (3..=10).contains(&hundreds) => 3,
                _ if hundreds >= 11 => 4,
                _ => 5,
            },
            L::French | L::Hindi => usize::from(n > 1),
            _ if self.info().plurals.len() == 1 => 0,
            _ => usize::from(n != 1),
        }
    }
}

/// One text, by its place among all. `texts::section::name` are all there are.
pub struct Text {
    at: usize,
    /// Its placeholders, sorted.
    names: &'static [&'static str],
    /// The tags whose element comes from where it is said.
    tags: &'static [&'static str],
    /// It has no tags at all.
    plain: bool,
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut at = 0;
    while at < a.len() && at < b.len() && a[at] == b[at] {
        at += 1;
    }
    at == a.len() && at == b.len()
}

const fn all_in(some: &[&str], all: &[&str]) -> bool {
    let mut at = 0;
    while at < some.len() {
        let mut other = 0;
        while other < all.len() && !same(some[at], all[other]) {
            other += 1;
        }
        if other == all.len() {
            return false;
        }
        at += 1;
    }
    some.len() == all.len()
}

pub type Wrap<'a> = &'a dyn Fn(Html) -> Html;

impl Text {
    /// Asked while compiling, by `say!` and `say_html!`.
    pub const fn takes(&self, names: &[&str], tags: &[&str], html: bool) {
        assert!(
            html || self.plain,
            "this text has tags: say it with say_html!"
        );
        assert!(
            all_in(names, self.names),
            "the placeholders of this text are others: see texts/en.toml"
        );
        assert!(
            all_in(tags, self.tags),
            "the tags of this text are others: see texts/en.toml"
        );
    }

    /// The forms, in the language that has them.
    fn said(&self, lang: Language) -> (Language, &'static [&'static str]) {
        match SAID[lang as usize][self.at] {
            [] => (Language::English, SAID[Language::English as usize][self.at]),
            forms => (lang, forms),
        }
    }

    /// Which form each number takes, and the forms: for assets/live.js, which counts by itself.
    pub fn forms(&self, lang: Language) -> (impl Fn(u64) -> usize, &'static [&'static str]) {
        let (lang, forms) = self.said(lang);
        (move |number| lang.form(number), forms)
    }

    pub fn fixed(&self, lang: Language) -> &'static str {
        self.said(lang).1[0]
    }

    /// The one form for this number.
    fn chosen(&self, lang: Language, count: Option<&str>) -> &'static str {
        let (lang, forms) = self.said(lang);
        // What is not a number has nothing to agree with: the last form is the general one.
        let number = count.and_then(|count| count.parse().ok());
        let form = number.map_or(forms.len() - 1, |number| lang.form(number));
        forms[form.min(forms.len() - 1)]
    }

    pub fn filled(&self, lang: Language, values: &[(&str, &dyn Display)]) -> String {
        let values: Vec<(&str, String)> = values
            .iter()
            .map(|(name, value)| (*name, value.to_string()))
            .collect();
        let count = values.iter().find(|(name, _)| *name == "count");
        let mut out = String::new();
        pieces(
            self.chosen(lang, count.map(|(_, count)| count.as_str())),
            |piece| match piece {
                Piece::Words(words) => out += words,
                Piece::Name(name) => {
                    let value = values.iter().find(|(known, _)| *known == name);
                    let value = value.map_or("", |(_, value)| value);
                    // Kept from changing places with the words around it: FSI and PDI.
                    if lang.info().right_to_left && name != "count" {
                        out.extend(["\u{2068}", value, "\u{2069}"]);
                    } else {
                        out += value;
                    }
                }
                Piece::Tag(..) => {}
            },
        );
        out
    }

    /// Whatever is not one of the text's own tags is escaped: a translation cannot bring in HTML.
    pub fn html(&self, lang: Language, values: &[(&str, Html)], wraps: &[(&str, Wrap)]) -> Html {
        let count = values.iter().find(|(name, _)| *name == "count");
        let count = count.map(|(_, count)| count.clone().into_string());
        let text = self.chosen(lang, count.as_deref());
        let value = |name: &str| {
            let value = values.iter().find(|(known, _)| *known == name);
            let value = value.map(|(_, value)| value);
            html! {
                @if let Some(value) = value {
                    @if lang.info().right_to_left && name != "count" { bdi { (value) } } @else { (value) }
                }
            }
        };
        let filled = |text: &'static str| {
            let mut parts = Vec::new();
            pieces(text, |piece| match piece {
                Piece::Words(words) => parts.push(html! { (words) }),
                Piece::Name(name) => parts.push(value(name)),
                Piece::Tag(..) => {}
            });
            html! { @for part in &parts { (part) } }
        };
        let mut parts = Vec::new();
        pieces(text, |piece| match piece {
            Piece::Words(words) => parts.push(html! { (words) }),
            Piece::Name(name) => parts.push(value(name)),
            Piece::Tag(name, inside) => {
                let inside = filled(inside);
                parts.push(match name {
                    "code" => html! { code { (inside) } },
                    "em" => html! { em { (inside) } },
                    "strong" => html! { strong { (inside) } },
                    _ => match wraps.iter().find(|(known, _)| *known == name) {
                        Some((_, wrap)) => wrap(inside),
                        None => inside,
                    },
                });
            }
        });
        html! { @for part in &parts { (part) } }
    }
}

enum Piece {
    Words(&'static str),
    Name(&'static str),
    /// A tag, and what is between it and its end.
    Tag(&'static str, &'static str),
}

/// The build has looked at every text: each `{` and `<` is closed.
fn pieces(text: &'static str, mut each: impl FnMut(Piece)) {
    let mut rest = text;
    while let Some(at) = rest.find(['{', '<']) {
        if at > 0 {
            each(Piece::Words(&rest[..at]));
        }
        let (inside, close) = (
            &rest[at + 1..],
            if rest[at..].starts_with('{') {
                '}'
            } else {
                '>'
            },
        );
        let Some((name, after)) = inside.split_once(close) else {
            return;
        };
        rest = after;
        if close == '}' {
            each(Piece::Name(name));
        } else if let Some(end) = after.find("</") {
            each(Piece::Tag(name, &after[..end]));
            rest = after[end..].split_once('>').map_or("", |(_, rest)| rest);
        }
    }
    if !rest.is_empty() {
        each(Piece::Words(rest));
    }
}

/// A text without markup. `&'static str`, or `String` if it has placeholders.
macro_rules! say {
    ($lang:expr, $section:ident :: $name:ident $(,)?) => {{
        const { $crate::texts::$section::$name.takes(&[], &[], false) };
        $crate::texts::$section::$name.fixed($lang)
    }};
    ($lang:expr, $section:ident :: $name:ident, $($key:ident = $value:expr),+ $(,)?) => {{
        const { $crate::texts::$section::$name.takes(&[$(stringify!($key)),+], &[], false) };
        $crate::texts::$section::$name.filled($lang, &[$((stringify!($key), &$value)),+])
    }};
}

/// A text as HTML: `name = value` for each `{name}`, and after a `;`, `tag: |inside| html! { … }` for each `<tag>`.
macro_rules! say_html {
    ($lang:expr, $section:ident :: $name:ident $(, $key:ident = $value:expr)* $(,)?
     $(; $($tag:ident : $wrap:expr),+ $(,)?)?) => {{
        const {
            $crate::texts::$section::$name.takes(&[$(stringify!($key)),*], &[$($(stringify!($tag)),+)?], true)
        };
        $crate::texts::$section::$name.html(
            $lang,
            &[$((stringify!($key), ::maud::html! { ($value) })),*],
            &[$($((stringify!($tag), &$wrap as $crate::texts::Wrap)),+)?],
        )
    }};
}

pub(crate) use {say, say_html};

#[cfg(test)]
mod tests {
    use maud::html;

    use super::Language::{self, *};
    use super::{Piece, Text, pieces};

    #[test]
    fn every_language_counts_by_its_own_rules() {
        let form = |language: Language, n: u64| language.info().plurals[language.form(n)];
        for (language, name, numbers) in [
            (English, "one", &[1][..]),
            (English, "other", &[0, 2, 11, 21]),
            (French, "one", &[0, 1]),
            (French, "other", &[2, 21]),
            (Japanese, "other", &[0, 1, 2]),
            (Russian, "one", &[1, 21, 101]),
            (Russian, "few", &[2, 4, 22, 104]),
            (Russian, "many", &[0, 5, 11, 12, 14, 20, 111, 112]),
            (Ukrainian, "few", &[3, 23]),
            (Polish, "one", &[1]),
            (Polish, "few", &[2, 4, 22, 102]),
            (Polish, "many", &[0, 5, 12, 21, 31, 101, 112]),
            (Arabic, "zero", &[0]),
            (Arabic, "one", &[1]),
            (Arabic, "two", &[2]),
            (Arabic, "few", &[3, 10, 103]),
            (Arabic, "many", &[11, 99, 111]),
            (Arabic, "other", &[100, 102, 200]),
        ] {
            for &n in numbers {
                assert_eq!(form(language, n), name, "{language:?} {n}");
            }
        }
        // None is in the list that no number reaches.
        for language in Language::known() {
            let reached: std::collections::BTreeSet<_> =
                (0..200).map(|n| language.form(n)).collect();
            assert_eq!(reached.len(), language.info().plurals.len(), "{language:?}");
        }
    }

    #[test]
    fn numbers_and_plurals_are_filled_in() {
        assert_eq!(say!(English, settings::cards, count = 1), "1 card");
        assert_eq!(
            say!(Portuguese, wiki::version_count, count = 2),
            "2 versões"
        );
        // One without a file yet, or without the text, says it in English, and counts as English does.
        let without = Language::known().find(|language| !language.is_offered());
        if let Some(language) = without {
            assert_eq!(say!(language, settings::cards, count = 21), "21 cards");
        }
        assert_eq!(
            (Russian.number(1234567), German.decimal(1.5)),
            ("1\u{a0}234\u{a0}567".into(), "1,5".into())
        );
    }

    #[test]
    fn what_people_wrote_is_escaped_and_kept_apart() {
        let name = "<b>";
        let said = say_html!(
            English,
            wiki::title_changed,
            from = name,
            to = html! { i { "x" } }
        );
        assert_eq!(
            said.into_string(),
            "The title changed from <em>&lt;b&gt;</em> to <em><i>x</i></em>."
        );
        let said = say_html!(English, wiki::old_version;
            current: |text| html! { a href="/a" { (text) } }, since: |text| html! { (text) });
        assert!(
            said.into_string()
                .contains("<a href=\"/a\">See the current one</a> or compare with it.")
        );
        let said = say!(PseudoRightToLeft, board::went_silent, name = "codex");
        assert!(said.contains("\u{2068}codex\u{2069}"), "{said:?}");
        let said = say_html!(PseudoRightToLeft, activity::archived_board, name = "x");
        assert!(said.into_string().contains("<bdi>x</bdi>"));
    }

    /// `say!` asks while compiling, so that these do not compile.
    #[test]
    fn a_text_is_only_said_with_what_it_takes() {
        let refused = |text: &'static Text, names: &'static [&str], tags: &'static [&str], html| {
            std::panic::catch_unwind(|| text.takes(names, tags, html)).is_err()
        };
        let silent = &super::board::went_silent;
        assert!(!refused(silent, &["name"], &[], false));
        assert!(refused(silent, &[], &[], false));
        assert!(refused(silent, &["agent"], &[], false));
        assert!(refused(silent, &["name", "agent"], &[], false));
        assert!(refused(&super::shell::board, &["name"], &[], false));
        assert!(!refused(
            &super::wiki::old_version,
            &[],
            &["current", "since"],
            true
        ));
        assert!(refused(&super::wiki::old_version, &[], &["current"], true));
        // A tag has no place in what is only text.
        assert!(refused(
            &super::wiki::old_version,
            &[],
            &["current", "since"],
            false
        ));
    }

    #[test]
    fn nothing_that_takes_no_arguments_has_a_placeholder() {
        for said in super::SAID
            .iter()
            .flat_map(|texts| texts.iter().copied().flatten())
        {
            assert!(!said.contains("{product}"), "{said}");
        }
        assert!(say!(English, connect::ask_for_first_cards).contains("Create cards on feedme for"));
    }

    #[test]
    fn a_text_is_taken_apart() {
        let mut found = Vec::new();
        pieces("a {b} <c>d {e}</c>f", |piece| {
            found.push(match piece {
                Piece::Words(words) => words.to_owned(),
                Piece::Name(name) => format!("={name}"),
                Piece::Tag(name, inside) => format!("{name}[{inside}]"),
            });
        });
        assert_eq!(found, ["a ", "=b", " ", "c[d {e}]", "f"]);
    }
}
