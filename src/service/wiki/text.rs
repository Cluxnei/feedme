//! What the wiki reads in a page's markdown, and the partial edits. Pure functions on text.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use super::formulas::escaped;
use crate::{Error, Result};

/// How a page's markdown is parsed, here and when it is rendered: both must see the same links. What is parsed
/// went through `formulas::escaped`.
pub const OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_WIKILINKS)
    .union(Options::ENABLE_FOOTNOTES)
    .union(Options::ENABLE_GFM)
    .union(Options::ENABLE_MATH);

const MAX_SLUG: usize = 64;

/// A slug for any text: `Versões e árvore` is `versoes-e-arvore`, and `設計 メモ` is `設計-メモ`. Letters with
/// accents lose them; those of other scripts stay as they are, composed (NFC) and in lowercase. Empty if
/// nothing in it can be kept. A slug is its own slug, which is how one is recognised.
pub fn slugify(text: &str) -> String {
    let lower: String = text.nfkc().flat_map(char::to_lowercase).collect();
    let mut slug = String::new();
    for c in lower.nfkc() {
        let base = c.nfd().next().filter(char::is_ascii_alphanumeric);
        match c {
            'a'..='z' | '0'..='9' => slug.push(c),
            // An accent that has no letter of its own to be part of.
            '\u{300}'..='\u{36f}' => {}
            _ if let Some(known) = without_accent(c) => slug.push_str(known),
            _ if let Some(base) = base => slug.push(base),
            _ if c.is_alphanumeric() => slug.push(c),
            // The vowels of Hindi or Thai. After anything else they are part of a sign, as in an emoji.
            _ if is_combining_mark(c)
                && !matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
                && slug.ends_with(|c: char| !c.is_ascii()) =>
            {
                slug.push(c);
            }
            _ if slug.is_empty() || slug.ends_with('-') => {}
            _ => slug.push('-'),
        }
    }
    if let Some((end, _)) = slug.char_indices().nth(MAX_SLUG) {
        slug.truncate(end);
    }
    slug.truncate(slug.trim_end_matches('-').len());
    slug
}

/// The letters of Europe whose accent is not a character of its own, or that become two. The search folds
/// them too (`service::search`).
pub(in crate::service) fn without_accent(c: char) -> Option<&'static str> {
    Some(match c {
        'æ' => "ae",
        'đ' | 'ð' => "d",
        'ı' => "i",
        'ł' => "l",
        'ø' => "o",
        'œ' => "oe",
        'ß' => "ss",
        _ => return None,
    })
}

/// What `slugify` made of a text up to version 1.1, when it kept only Latin letters, if that was another slug.
/// It says less than the text does, and may be the slug of a page about something else: a link goes by it only
/// to a page that had the link's own words for a title (see `wiki::linked_pages`).
pub fn former_slug(text: &str) -> Option<String> {
    Some(only_latin(text)).filter(|former| !former.is_empty() && *former != slugify(text))
}

fn only_latin(text: &str) -> String {
    let mut slug = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        let kept = match c {
            'a'..='z' | '0'..='9' => {
                slug.push(c);
                continue;
            }
            'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
            'æ' => "ae",
            'ç' | 'ć' | 'č' => "c",
            'ď' | 'đ' | 'ð' => "d",
            'è'..='ë' | 'ē' | 'ę' | 'ě' => "e",
            'ğ' => "g",
            'ì'..='ï' | 'ī' | 'ı' => "i",
            'ł' => "l",
            'ñ' | 'ń' | 'ň' => "n",
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => "o",
            'œ' => "oe",
            'ř' => "r",
            'ś' | 'š' | 'ş' | 'ș' => "s",
            'ß' => "ss",
            'ť' | 'ţ' | 'ț' => "t",
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => "u",
            'ý' | 'ÿ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            // A combining accent, in text that is not composed.
            '\u{300}'..='\u{36f}' => "",
            _ if slug.is_empty() || slug.ends_with('-') => "",
            _ => "-",
        };
        slug.push_str(kept);
    }
    slug.truncate(MAX_SLUG);
    slug.truncate(slug.trim_end_matches('-').len());
    slug
}

/// `page#heading` as its two parts. `C# guide` is a page's name.
pub fn page_and_heading(name: &str) -> (&str, Option<&str>) {
    match name.split_once('#') {
        Some((page, heading)) if heading.starts_with(|c: char| !c.is_whitespace()) => {
            (page, Some(heading))
        }
        _ => (name, None),
    }
}

/// The names that `[[name]]` and `[[name|text]]` refer to, outside code.
pub fn links(body: &str) -> BTreeSet<String> {
    links_as_written(body).into_keys().collect()
}

/// `links`, each with its name as it was written: one of them, if several make the same slug.
pub fn links_as_written(body: &str) -> BTreeMap<String, String> {
    Parser::new_ext(&escaped(body, OPTIONS).text, OPTIONS)
        .filter_map(|event| match event {
            Event::Start(
                Tag::Link {
                    link_type: LinkType::WikiLink { .. },
                    dest_url,
                    ..
                }
                | Tag::Image {
                    link_type: LinkType::WikiLink { .. },
                    dest_url,
                    ..
                },
            ) => {
                let (page, _) = page_and_heading(&dest_url);
                Some((slugify(page), page.to_owned()))
            }
            _ => None,
        })
        .filter(|(name, _)| !name.is_empty())
        .collect()
}

/// A heading and what is under it, up to the next heading of its level or above.
#[derive(Debug, Serialize)]
pub struct Heading {
    pub level: u8,
    pub heading: String,
    /// Tells headings with the same text apart.
    pub anchor: String,
    /// The characters under it, subsections included.
    pub size: usize,
    #[serde(skip)]
    content: Range<usize>,
}

/// The headings, in order. One inside a list or a quote is not a section.
pub fn outline(body: &str) -> Vec<Heading> {
    let mut found: Vec<(usize, Heading)> = Vec::new();
    let mut anchors = Anchors::default();
    let mut depth = 0;
    let mut text: Option<String> = None;
    let read = escaped(body, OPTIONS);
    for (event, range) in Parser::new_ext(&read.text, OPTIONS).into_offset_iter() {
        let range = read.original(range.start)..read.original(range.end);
        match event {
            Event::Start(tag) => {
                if depth == 0 && matches!(tag, Tag::Heading { .. }) {
                    text = Some(String::new());
                }
                depth += 1;
            }
            Event::End(tag) => {
                depth -= 1;
                let (0, TagEnd::Heading(level)) = (depth, tag) else {
                    continue;
                };
                let heading = text.take().unwrap_or_default().trim().to_owned();
                // The range may or may not take in the end of the line.
                let content = match body[range.end..].find('\n') {
                    _ if body[..range.end].ends_with('\n') => range.end,
                    Some(at) => range.end + at + 1,
                    None => body.len(),
                };
                let heading = Heading {
                    level: level as u8,
                    anchor: anchors.next(&heading),
                    heading,
                    size: 0,
                    content: content..body.len(),
                };
                found.push((range.start, heading));
            }
            Event::Text(piece) | Event::Code(piece) => {
                if let Some(text) = &mut text {
                    text.push_str(&piece);
                }
            }
            Event::InlineMath(piece) => {
                if let Some(text) = &mut text {
                    text.push_str(&format!("${piece}$"));
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(text) = &mut text {
                    text.push(' ');
                }
            }
            _ => {}
        }
    }
    for i in 0..found.len() {
        let level = found[i].1.level;
        let next = found[i + 1..].iter().find(|(_, next)| next.level <= level);
        let end = next.map_or(body.len(), |(start, _)| *start);
        let heading = &mut found[i].1;
        heading.content.end = end;
        heading.size = heading.content(body).chars().count();
    }
    found.into_iter().map(|(_, heading)| heading).collect()
}

impl Heading {
    fn content<'a>(&self, body: &'a str) -> &'a str {
        body[self.content.clone()].trim_matches('\n')
    }
}

/// Gives each heading an anchor of its own: `notes`, `notes-2`.
#[derive(Default)]
pub struct Anchors {
    taken: HashSet<String>,
    /// The last number given to each text, so that many equal headings stay cheap.
    last: HashMap<String, usize>,
}

impl Anchors {
    /// Keeps one that was given already from being given again.
    pub fn take(&mut self, anchor: &str) {
        self.taken.insert(anchor.to_owned());
    }

    pub fn next(&mut self, heading: &str) -> String {
        let mut base = slugify(heading);
        if base.is_empty() {
            base.push_str("section");
        }
        let last = self.last.entry(base.clone()).or_insert(0);
        loop {
            *last += 1;
            let anchor = match *last {
                1 => base.clone(),
                n => format!("{base}-{n}"),
            };
            if self.taken.insert(anchor.clone()) {
                return anchor;
            }
        }
    }
}

/// The section under the only heading with this text, or with this anchor.
fn find_section(body: &str, reference: &str) -> Result<Heading> {
    let wanted = reference.trim_start_matches('#').trim();
    let mut headings = outline(body);
    let same: Vec<usize> = (0..headings.len())
        .filter(|&i| headings[i].heading == wanted)
        .collect();
    let index = match same[..] {
        [only] => only,
        [] => headings
            .iter()
            .position(|heading| heading.anchor == wanted)
            .ok_or_else(|| {
                let message = format!("no heading \"{wanted}\"; the outline lists them");
                Error::invalid("section", message)
            })?,
        _ => {
            let anchors: Vec<&str> = same.iter().map(|&i| &*headings[i].anchor).collect();
            let message = format!(
                "{} headings say \"{wanted}\"; use one of the anchors {}",
                same.len(),
                anchors.join(", ")
            );
            return Err(Error::invalid("section", message));
        }
    };
    Ok(headings.swap_remove(index))
}

/// A section's heading and its text, without the heading's own line.
pub fn section(body: &str, reference: &str) -> Result<(Heading, String)> {
    let heading = find_section(body, reference)?;
    let text = heading.content(body).to_owned();
    Ok((heading, text))
}

/// Adds `text` as a new block at the end.
pub fn append(body: &str, text: &str) -> String {
    let (before, text) = (body.trim_end_matches('\n'), text.trim_matches('\n'));
    match (before, text) {
        (_, "") => body.to_owned(),
        ("", _) => format!("{text}\n"),
        _ => format!("{before}\n\n{text}\n"),
    }
}

/// Replaces the only occurrence of `old`.
pub fn replace(body: &str, old: &str, new: &str) -> Result<String> {
    if old.is_empty() {
        return Err(Error::invalid("replace", "old is empty"));
    }
    match (body.find(old), body.rfind(old)) {
        (Some(first), Some(last)) if first == last => Ok(body.replacen(old, new, 1)),
        (Some(_), _) => Err(Error::invalid(
            "replace",
            "old is in the page more than once; include more of the text around it",
        )),
        _ => Err(Error::invalid("replace", "old is not in the page")),
    }
}

/// Replaces what is under a heading, subsections included. The heading's line stays.
pub fn replace_section(body: &str, reference: &str, text: &str) -> Result<String> {
    let heading = find_section(body, reference)?;
    let text = text.trim_matches('\n');
    if text == heading.content(body) {
        return Ok(body.to_owned());
    }
    let mut result = body[..heading.content.start].to_owned();
    if !result.ends_with('\n') {
        result.push('\n');
    }
    if !text.is_empty() {
        result.push('\n');
        result.push_str(text);
        result.push('\n');
    }
    let rest = &body[heading.content.end..];
    if !rest.is_empty() {
        result.push('\n');
        result.push_str(rest);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message<T: std::fmt::Debug>(result: Result<T>) -> String {
        result.unwrap_err().to_string()
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("Versões e árvore!"), "versoes-e-arvore");
        assert_eq!(slugify("  API / v2 (beta) "), "api-v2-beta");
        assert_eq!(slugify("e\u{301}"), "e");
        assert_eq!(slugify("--a__b--"), "a-b");
        for (title, slug) in [
            ("設計 メモ（下書き）", "設計-メモ-下書き"),
            ("Отчёт за 3 КВАРТАЛ", "отчёт-за-3-квартал"),
            ("تقرير الأداء", "تقرير-الأداء"),
            ("हिन्दी में", "हिन्दी-में"),
            ("Tiếng Việt", "tieng-viet"),
            ("İstanbul Işığı", "istanbul-isigi"),
            ("ＡＢＣ ｶﾞ", "abc-ガ"),
            // Decomposed, as macOS has it.
            (
                "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af} か\u{3099}",
                "한글-が",
            ),
            ("❤\u{fe0f} 1\u{fe0f}\u{20e3} 🚀", "1"),
            ("🚀", ""),
        ] {
            assert_eq!(slugify(title), slug, "{title}");
        }
        assert_eq!(slugify(&"語".repeat(80)).chars().count(), 64);
        let long = slugify(&"palavra ".repeat(20));
        assert!(long.len() <= MAX_SLUG && !long.ends_with('-'));
        assert_eq!(slugify(&long), long);
    }

    #[test]
    fn links_are_not_found_in_code() {
        let body = "[[a]] and [[b|the B]], [[Título Novo]] `[[code]]` ``[[c`ode]]``\n\n\
                    ```\n[[fenced]]\n```\n\n    [[indented]]\n\n\
                    ~~~md\n[[tildes]]\n~~~\n\n- [[in-list]] **[[bold]]**\n\n\
                    | x |\n|---|\n| [[cell\\|text]] |\n\n\\[[escaped]] [[]] [[ ]] [[open\n";
        let found: Vec<String> = links(body).into_iter().collect();
        assert_eq!(found, ["a", "b", "bold", "cell", "in-list", "titulo-novo"]);
    }

    const BODY: &str = "\
intro

# One

first

## Notes

n1

```sh
# Two
```

# Two

Setext
------

s

## Notes

n2
";

    #[test]
    fn outline_and_sections() {
        let outline = outline(BODY);
        let seen: Vec<_> = outline
            .iter()
            .map(|h| (h.level, h.heading.as_str(), h.anchor.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                (1, "One", "one"),
                (2, "Notes", "notes"),
                (1, "Two", "two"),
                (2, "Setext", "setext"),
                (2, "Notes", "notes-2"),
            ]
        );
        assert_eq!(outline[4].size, 2);
        assert_eq!(section(BODY, "Setext").unwrap().1, "s");
        assert_eq!(section(BODY, "notes-2").unwrap().1, "n2");
        assert_eq!(
            section(BODY, "## Two").unwrap().1,
            "Setext\n------\n\ns\n\n## Notes\n\nn2"
        );
        assert!(message(section(BODY, "Three")).contains("no heading"));
        assert!(message(section(BODY, "Notes")).contains("notes, notes-2"));
        assert_eq!(super::outline("> # Quoted\n\n- # Listed\n").len(), 0);
    }

    #[test]
    fn anchors_stay_unique() {
        let anchors: Vec<String> = outline("# A\n# A 2\n# A\n# !\n")
            .into_iter()
            .map(|heading| heading.anchor)
            .collect();
        assert_eq!(anchors, ["a", "a-2", "a-3", "section"]);
    }

    #[test]
    fn replaces_a_section() {
        let one = replace_section(BODY, "One", "\nnew\n").unwrap();
        assert!(one.starts_with("intro\n\n# One\n\nnew\n\n# Two\n"), "{one}");
        let last = replace_section(BODY, "notes-2", "end").unwrap();
        assert!(last.ends_with("## Notes\n\nend\n"), "{last}");
        // What was read can be written back, and changes nothing.
        for heading in ["One", "notes", "Two", "Setext", "notes-2"] {
            let text = section(BODY, heading).unwrap().1;
            assert_eq!(replace_section(BODY, heading, &text).unwrap(), BODY);
        }
        assert_eq!(replace_section("# A", "A", "x").unwrap(), "# A\n\nx\n");
        assert_eq!(
            replace_section("# A\nx\n# B\n", "A", "").unwrap(),
            "# A\n\n# B\n"
        );
    }

    #[test]
    fn appends_and_replaces() {
        assert_eq!(append("a\n\n", "\n- b\n"), "a\n\n- b\n");
        assert_eq!(append("", "b"), "b\n");
        assert_eq!(append("a", "\n"), "a");
        assert_eq!(replace("a b c", "b", "$0").unwrap(), "a $0 c");
        assert!(message(replace("a b", "x", "")).contains("not in the page"));
        assert!(message(replace("b b", "b", "")).contains("more than once"));
        // Overlapping occurrences are ambiguous too.
        assert!(message(replace("aaa", "aa", "")).contains("more than once"));
        assert!(message(replace("a", "", "b")).contains("empty"));
    }
}
