//! What can be read on a frame, for the search: the text between its tags, never its scripts or styles.
//!
//! The text is whatever somebody sent, so this goes over it once from the start to the end, whatever is in it: nothing
//! is looked for twice, nothing nests, and what comes out is cut at `MAX`. It is no parser of HTML, and does not have to
//! be: nothing is shown or run by what it says. Where it follows the rules of browsers, it is so that a script does not end
//! before it does.

use super::Kind;

/// In bytes, of what comes out.
const MAX: usize = 200 * 1024;

/// What is in these is no element, up to their end tag, and is not shown.
const RAW: [&str; 7] = [
    "script", "style", "title", "iframe", "noscript", "noembed", "noframes",
];
/// Elements that are not shown, with what is in them.
const HIDDEN: [&str; 2] = ["template", "metadata"];
/// Inside of a word or a line. Any other element ends it.
const INLINE: [&str; 27] = [
    "a", "abbr", "b", "bdi", "bdo", "cite", "code", "data", "del", "dfn", "em", "font", "i", "ins",
    "kbd", "mark", "q", "s", "samp", "small", "span", "strong", "sub", "sup", "time", "u", "var",
];

/// The text that a page shows, a paragraph for each block. Its entities stay as they are written, `&eacute;`: they say the
/// same in markdown, which is how the search reads it.
pub fn visible(body: &str, kind: Kind) -> String {
    let mut out = Out::default();
    let mut scan = Scan::new(body);
    // How deep in `<svg>`, where the rules of XML hold for some things.
    let mut svg = u32::from(kind == Kind::Svg);
    let mut hidden: Option<(&str, u32)> = None;
    while !out.full {
        let Some(part) = scan.next(svg > 0) else {
            break;
        };
        match part {
            Part::Text(text) if hidden.is_none() => out.push(text),
            Part::Text(_) => {}
            Part::Start { name, closed } => {
                let is = |known: &&str| name.eq_ignore_ascii_case(known);
                // Only in SVG does `<script/>` have no end.
                let empty = closed && svg > 0;
                // That of an image is read out.
                let raw = RAW.iter().find(|known| is(known));
                let raw = raw.filter(|known| svg == 0 || !["title", "noscript"].contains(*known));
                if let Some(raw) = raw.filter(|_| !empty) {
                    scan.skip_to_end_of(raw, svg > 0);
                }
                match &mut hidden {
                    Some((inside, depth)) => *depth += u32::from(is(inside) && !empty),
                    None => {
                        let known = HIDDEN.into_iter().find(|known| is(known));
                        hidden = known.filter(|_| !empty).map(|known| (known, 1));
                    }
                }
                if is(&"svg") && !closed {
                    svg = svg.saturating_add(1);
                }
                out.element(name);
            }
            Part::End(name) => {
                if name.eq_ignore_ascii_case("svg") && svg > u32::from(kind == Kind::Svg) {
                    svg -= 1;
                }
                if let Some((inside, depth)) = &mut hidden
                    && name.eq_ignore_ascii_case(inside)
                {
                    *depth -= 1;
                    if *depth == 0 {
                        hidden = None;
                    }
                }
                out.element(name);
            }
        }
    }
    out.text
}

/// Whether the first element is `<svg>`, whatever is said before it.
pub fn is_svg(body: &str) -> bool {
    let mut scan = Scan::new(body);
    while let Some(part) = scan.next(false) {
        if let Part::Start { name, .. } = part {
            return name.eq_ignore_ascii_case("svg");
        }
    }
    false
}

enum Part<'a> {
    Text(&'a str),
    Start { name: &'a str, closed: bool },
    End(&'a str),
}

/// Goes over a body, and never back.
struct Scan<'a> {
    body: &'a str,
    at: usize,
}

impl<'a> Scan<'a> {
    fn new(body: &'a str) -> Self {
        Self { body, at: 0 }
    }

    /// Up to the first `end` from here, and past it. All that is left if there is none.
    fn until(&mut self, end: &str) -> &'a str {
        let rest = &self.body[self.at..];
        let (text, next) = match rest.find(end) {
            Some(found) => (&rest[..found], found + end.len()),
            None => (rest, rest.len()),
        };
        self.at += next;
        text
    }

    fn next(&mut self, in_svg: bool) -> Option<Part<'a>> {
        loop {
            let rest = &self.body[self.at..];
            if rest.is_empty() {
                return None;
            }
            let Some(after) = rest.strip_prefix('<') else {
                let end = rest.find('<').unwrap_or(rest.len());
                self.at += end;
                return Some(Part::Text(&rest[..end]));
            };
            if after.starts_with("!--") {
                self.at += 4;
                self.comment();
            } else if in_svg && after.starts_with("![CDATA[") {
                self.at += "<![CDATA[".len();
                return Some(Part::Text(self.until("]]>")));
            } else if after.starts_with(['!', '?']) {
                self.until(">");
            } else if let Some(name) = after.strip_prefix('/') {
                self.at += 2;
                if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
                    self.until(">");
                    continue;
                }
                let (name, _) = self.tag();
                return Some(Part::End(name));
            } else if after.starts_with(|c: char| c.is_ascii_alphabetic()) {
                self.at += 1;
                let (name, closed) = self.tag();
                return Some(Part::Start { name, closed });
            } else {
                self.at += 1;
                return Some(Part::Text("<"));
            }
        }
    }

    /// To the end of a comment, from after its `<!--`, whose dashes may be those that end it.
    fn comment(&mut self) {
        let bytes = self.body.as_bytes();
        let mut at = self.at - 2;
        loop {
            match bytes[at..] {
                [] => break,
                [b'-', b'-', b'>', ..] => {
                    at += 3;
                    break;
                }
                [b'-', b'-', b'!', b'>', ..] => {
                    at += 4;
                    break;
                }
                _ => at += 1,
            }
        }
        self.at = at;
    }

    /// The name of a tag, from its first letter, and whether it says `/>`. Goes past its end, which is not in the
    /// value of an attribute.
    fn tag(&mut self) -> (&'a str, bool) {
        let bytes = self.body.as_bytes();
        let start = self.at;
        let ends = |byte: u8| byte.is_ascii_whitespace() || matches!(byte, b'/' | b'>');
        let mut at = start;
        while at < bytes.len() && !ends(bytes[at]) {
            at += 1;
        }
        let name = &self.body[start..at];
        let mut before = b' ';
        while let Some(&byte) = bytes.get(at) {
            at += 1;
            match byte {
                b'>' => {
                    self.at = at;
                    return (name, before == b'/');
                }
                b'"' | b'\'' if before == b'=' => {
                    while at < bytes.len() && bytes[at] != byte {
                        at += 1;
                    }
                    at = (at + 1).min(bytes.len());
                    before = byte;
                }
                _ if byte.is_ascii_whitespace() && before == b'=' => {}
                _ => before = byte,
            }
        }
        self.at = at;
        (name, false)
    }

    /// Past the end tag of an element with nothing but text in it.
    fn skip_to_end_of(&mut self, name: &str, in_svg: bool) {
        /// Of a script, which may have one in a comment: `<!-- <script> </script> -->` is all inside of it.
        #[derive(PartialEq)]
        enum Within {
            Code,
            Comment,
            Script,
        }
        let bytes = self.body.as_bytes();
        let tag = |at: usize| {
            let end = at + name.len();
            bytes
                .get(at..end)
                .is_some_and(|found| found.eq_ignore_ascii_case(name.as_bytes()))
                && bytes
                    .get(end)
                    .is_some_and(|c| c.is_ascii_whitespace() || matches!(c, b'/' | b'>'))
        };
        let comments = name == "script" && !in_svg;
        let mut within = Within::Code;
        let mut at = self.at;
        while at < bytes.len() {
            match bytes[at..] {
                [b'<', b'/', ..] if tag(at + 2) => {
                    if within != Within::Script {
                        self.at = at + 2;
                        self.tag();
                        return;
                    }
                    within = Within::Comment;
                    at += 2;
                }
                // Its dashes may be those that end it.
                [b'<', b'!', b'-', b'-', ..] if comments && within == Within::Code => {
                    within = Within::Comment;
                    at += 2;
                }
                [b'<', ..] if within == Within::Comment && tag(at + 1) => {
                    within = Within::Script;
                    at += 1;
                }
                [b'-', b'-', b'>', ..] => {
                    within = Within::Code;
                    at += 3;
                }
                _ => at += 1,
            }
        }
        self.at = at;
    }
}

#[derive(Default)]
struct Out {
    text: String,
    /// What goes before the next letter, if there was one before.
    space: bool,
    paragraph: bool,
    full: bool,
}

impl Out {
    fn element(&mut self, name: &str) {
        self.paragraph |= !INLINE.iter().any(|known| name.eq_ignore_ascii_case(known));
    }

    fn push(&mut self, text: &str) {
        for c in text.chars() {
            if c.is_whitespace() {
                self.space = true;
                continue;
            }
            if self.text.len() >= MAX {
                self.full = true;
                return;
            }
            if !self.text.is_empty() && (self.space || self.paragraph) {
                self.text
                    .push_str(if self.paragraph { "\n\n" } else { " " });
            }
            (self.space, self.paragraph) = (false, false);
            self.text.push(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn html(body: &str) -> String {
        visible(body, Kind::Html).replace("\n\n", "|")
    }

    #[test]
    fn only_what_is_shown_is_kept() {
        for (body, text) in [
            ("plain", "plain"),
            (
                "<h1>Log <b>i</b>n</h1>\n  <p>Your\n   e-mail</p>",
                "Log in|Your e-mail",
            ),
            ("a<br>b<div>c</div>d", "a|b|c|d"),
            (
                "<!doctype html><html><head><title>T</title><style>p { color: red }</style></head><body>Oi</body>",
                "Oi",
            ),
            ("a<script>var secret = '<p>no</p>';</script>b", "a|b"),
            ("a<SCRIPT type=module>no</ScRiPt >b", "a|b"),
            ("a<script>no</scripty>no</script\n>b", "a|b"),
            ("a<style>no", "a"),
            ("a<script>no</script", "a"),
            // What browsers do with a script in a comment in a script.
            ("a<script><!-- <script>no</script> no --></script>b", "a|b"),
            ("a<script><!-- no</script>b", "a|b"),
            ("a<script><!--></script>b<script>no</script>", "a|b"),
            ("a<!-- no <p>no</p> -->b<!-->c<!--->d<!--no--!>e", "abcde"),
            ("a<!-- no", "a"),
            (
                "a<template><p>no<template>no</template>no</p></template>b",
                "a|b",
            ),
            ("a<noscript>no</noscript><iframe>no</iframe>b", "a|b"),
            // The end of a tag is not in its attributes.
            ("a<p title=\"no > no\" data-x = '>no' b=no/>b", "a|b"),
            ("a<p title=\"no", "a"),
            ("a<p class=no\">b", "a|b"),
            // Not a tag.
            ("1 < 2 && 3 <4", "1 < 2 && 3 <4"),
            ("a</ no>b<?no?>c<![CDATA[no]]>d", "abcd"),
            // As markdown reads it.
            (
                "A&ccedil;&atilde;o &lt;b&gt;",
                "A&ccedil;&atilde;o &lt;b&gt;",
            ),
            ("", ""),
            ("<", "<"),
            ("a</", "a"),
            ("é<ç>ã</é>", "é<ç>ã"),
        ] {
            assert_eq!(html(body), text, "{body}");
        }
    }

    #[test]
    fn an_image_has_text_too() {
        let svg = |body: &str| visible(body, Kind::Svg).replace("\n\n", "|");
        for (body, text) in [
            (
                "<?xml version=\"1.0\"?><svg><title>Sales</title><style>.a{}</style><text x=\"1\">2026</text></svg>",
                "Sales|2026",
            ),
            ("<svg><script/><text>a</text><style/>b</svg>", "a|b"),
            (
                "<svg><script><![CDATA[no]]></script><text><![CDATA[a < b]]></text></svg>",
                "a < b",
            ),
            (
                "<svg><metadata><x>no</x></metadata><text>a</text></svg>",
                "a",
            ),
        ] {
            assert_eq!(svg(body), text, "{body}");
        }
        // Inside of a page, for as long as it goes on.
        assert_eq!(html("<svg><script/>a</svg>b<script/>no</script>c"), "a|b|c");
        assert_eq!(html("</svg></svg>a<script/>no"), "a");
    }

    #[test]
    fn an_svg_begins_with_one() {
        for body in [
            "<svg/>",
            " \n<?xml version=\"1.0\"?>\n<!-- <p> --><!DOCTYPE svg PUBLIC \"x\" \"y\"><SVG width=1>",
        ] {
            assert!(is_svg(body), "{body}");
        }
        for body in ["", "text", "<p><svg/></p>", "<svgs>", "<!-- <svg>"] {
            assert!(!is_svg(body), "{body}");
        }
    }

    /// Whatever somebody repeats, it is gone over once.
    #[test]
    fn hostile_bodies_take_no_longer() {
        let size = super::super::MAX_BODY;
        for part in [
            "<",
            "<!--",
            "<!---->",
            "<!-",
            "--",
            "</",
            "<a",
            "<a ",
            "<a b",
            "<a b='",
            "<a b=\"\"",
            "<script>",
            "<script></script>",
            "<script><!--",
            "<!--<script>",
            "<style><",
            "<style></style>",
            "</style",
            "<template>",
            "<template></template>",
            "<svg>",
            "<svg><![CDATA[",
            "<svg></svg>",
            "<div>",
            "<?",
            "<![CDATA[",
            "]]>",
            "\0",
            "é",
            "&",
            "<a b=c d>x",
            "a ",
            "<p>x",
        ] {
            let body = part.repeat(size / part.len());
            for kind in [Kind::Html, Kind::Svg] {
                let begun = Instant::now();
                let text = visible(&body, kind);
                assert!(text.len() <= MAX + 8, "{part}");
                is_svg(&body);
                // Far more than it takes, and far less than going over it twice for each part would.
                assert!(begun.elapsed() < Duration::from_secs(5), "{part}");
            }
        }
    }
}
