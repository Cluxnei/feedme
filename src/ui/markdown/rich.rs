//! What a text has besides its words: code in colours, formulas, alerts, footnotes, and headings with an
//! address. Everything here becomes HTML of ours, and whatever HTML the text has of its own becomes text.

use std::collections::hash_map::{DefaultHasher, Entry};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::ops::Range;

use maud::{Html, html};
use pulldown_cmark::{
    BlockQuoteKind, CodeBlockKind, CowStr, Event, LinkType, Options, Parser, Tag, TagEnd,
};

use super::{code, math};
use crate::Language;
use crate::service::wiki::text::{Anchors, outline, slugify};
use crate::texts::say;

/// The lines that long code shows until it is opened. The same as in assets/rich.css.
const FOLDED: usize = 40;

/// Before a piece of HTML that shows as text: no key of a card in it is a link. The parser lets no text begin so.
pub const WRITTEN: char = '\0';

/// A larger one is only text: drawing it could take a reader's browser too long.
const MAX_DIAGRAM: usize = 20_000;

type Events<'a> = Vec<(Event<'a>, Range<usize>)>;

/// The events of a text that went through `formulas::escaped`, ready for `push_html` but for its links. `ids` comes before each address in
/// the text, for the pages that show more than one text.
pub fn events<'a>(
    lang: Language,
    source: &'a str,
    options: Options,
    ids: &'a str,
) -> std::vec::IntoIter<Event<'a>> {
    let mut parsed: VecDeque<_> = Parser::new_ext(source, options)
        .into_offset_iter()
        .collect();
    let anchors = anchors(source, &parsed);
    let mut rich = Rich {
        lang,
        ids,
        numbered: numbered(&anchors),
        taken: anchors.values().cloned().collect(),
        anchors,
        notes: HashMap::new(),
        order: Vec::new(),
        numbers: HashMap::new(),
        code: code::Budget::new(),
        blocks: HashMap::new(),
        out: Vec::new(),
    };
    // Footnotes go last, wherever they were written.
    let (mut named, mut again) = (Vec::new(), Vec::new());
    let mut text = Events::new();
    while let Some((event, range)) = parsed.pop_front() {
        let Event::Start(Tag::FootnoteDefinition(name)) = event else {
            text.push((event, range));
            continue;
        };
        let mut note = Events::new();
        while let Some((event, range)) = parsed.pop_front() {
            if event == Event::End(TagEnd::FootnoteDefinition) {
                break;
            }
            note.push((event, range));
        }
        // The second of a name is never the one that is meant.
        match rich.notes.entry(name) {
            Entry::Occupied(first) => again.push((first.key().clone(), note)),
            Entry::Vacant(free) => {
                named.push(free.key().clone());
                free.insert(note);
            }
        }
    }
    rich.walk(text);
    // One that nothing leads to shows as it was written, after the text.
    let (mut reached, mut looked) = (HashSet::new(), 0);
    for name in named {
        rich.reach(looked, &mut reached);
        looked = rich.order.len();
        if !reached.contains(&name)
            && let Some(note) = rich.notes.remove(&name)
        {
            rich.loose(&name, note);
        }
    }
    for (name, note) in again {
        rich.loose(&name, note);
    }
    rich.footnotes();
    name_details(&mut rich.out, ids);
    rich.out.into_iter()
}

/// Gives each `<details>` that people wrote an id, so that one that is open stays so through a live update. It is
/// made of what stays when the text changes: its summary, the heading that it is under, and the one it is in.
fn name_details(out: &mut [Event], ids: &str) {
    fn hash(what: impl Hash) -> u64 {
        let mut hasher = DefaultHasher::new();
        what.hash(&mut hasher);
        hasher.finish() >> 16
    }
    let mut same: HashMap<u64, usize> = HashMap::new();
    // Hashed once, however many are under it.
    let (mut heading, mut under, mut in_heading) = (String::new(), 0, false);
    // The ones that are open here, from the outermost.
    let mut around: Vec<u64> = Vec::new();
    for at in 0..out.len() {
        match &out[at] {
            Event::Start(Tag::Heading { .. }) => (heading, in_heading) = (String::new(), true),
            Event::End(TagEnd::Heading(_)) => (under, in_heading) = (hash(&heading), false),
            Event::Text(text) | Event::Code(text) if in_heading => heading.push_str(text),
            Event::Html(html) => match tag_name(html).as_deref() {
                Some("details") => {
                    let key = hash((around.last(), under, summary(&out[at + 1..])));
                    around.push(key);
                    let number = same.entry(key).or_insert(0);
                    *number += 1;
                    let again = match number {
                        1 => String::new(),
                        number => format!(":{number}"),
                    };
                    let open = format!("<details id=\"{ids}details:{key:x}{again}\">");
                    out[at] = Event::Html(open.into());
                }
                Some("/details") => {
                    around.pop();
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// What the summary of a `<details>` says, from what comes after it.
fn summary(after: &[Event]) -> String {
    let mut text = String::new();
    for event in after {
        match event {
            Event::Html(html) => {
                if let Some("details" | "/details" | "/summary") = tag_name(html).as_deref() {
                    break;
                }
            }
            Event::Text(part) | Event::Code(part) | Event::InlineHtml(part) => text.push_str(part),
            _ => {}
        }
    }
    text
}

/// The address of each heading, by where it starts: as the outline gives it to agents, and after
/// those, the ones that are in a list or a quote, which are not in the outline.
fn anchors(source: &str, parsed: &VecDeque<(Event, Range<usize>)>) -> HashMap<usize, String> {
    let mut given = Anchors::default();
    let mut outline = outline(source).into_iter();
    let mut found = HashMap::new();
    let mut nested = Vec::new();
    let mut depth = 0;
    let mut text = None;
    for (event, range) in parsed {
        match event {
            Event::Start(tag) => {
                if matches!(tag, Tag::Heading { .. }) {
                    if depth > 0 {
                        text = Some((range.start, String::new()));
                    } else if let Some(heading) = outline.next() {
                        given.take(&heading.anchor);
                        found.insert(range.start, heading.anchor);
                    }
                }
                depth += 1;
            }
            Event::End(tag) => {
                depth -= 1;
                if matches!(tag, TagEnd::Heading(_)) {
                    nested.extend(text.take());
                }
            }
            Event::Text(piece) | Event::Code(piece) => {
                if let Some((_, text)) = &mut text {
                    text.push_str(piece);
                }
            }
            _ => {}
        }
    }
    found.extend(nested.into_iter().map(|(at, text)| (at, given.next(&text))));
    found
}

/// The addresses of the headings that say the same: `notes`, `notes-2`. Which one has which changes when
/// another is added, so they are no `id`: what live.js knows a line by is its own.
fn numbered(anchors: &HashMap<usize, String>) -> HashSet<String> {
    let all: HashSet<&str> = anchors.values().map(String::as_str).collect();
    let first = |anchor: &str| {
        let (first, number) = anchor.rsplit_once('-')?;
        (number.parse::<usize>().is_ok() && all.contains(first)).then(|| first.to_owned())
    };
    let pairs = all
        .iter()
        .filter_map(|&anchor| Some([first(anchor)?, anchor.to_owned()]));
    pairs.flatten().collect()
}

struct Rich<'a> {
    lang: Language,
    ids: &'a str,
    anchors: HashMap<usize, String>,
    numbered: HashSet<String>,
    taken: HashSet<String>,
    notes: HashMap<CowStr<'a>, Events<'a>>,
    /// The footnotes that something refers to, by number.
    order: Vec<CowStr<'a>>,
    /// The number that each of them has: a text may have thousands.
    numbers: HashMap<CowStr<'a>, usize>,
    code: code::Budget,
    /// How many blocks of code there were of each text.
    blocks: HashMap<u64, usize>,
    out: Vec<Event<'a>>,
}

impl<'a> Rich<'a> {
    fn html(&mut self, html: Html) {
        self.out.push(Event::Html(html.into_string().into()));
    }

    fn open(&mut self, html: Html, tag: &str) {
        let html = html.into_string();
        let open = html.strip_suffix(tag).unwrap_or(&html).to_owned();
        self.out.push(Event::Html(open.into()));
    }

    fn walk(&mut self, events: Events<'a>) {
        let (mut heading, mut named) = (String::new(), false);
        let mut events = events.into_iter();
        while let Some((event, range)) = events.next() {
            match event {
                Event::Html(text) | Event::InlineHtml(text) => self.written_html(&text),
                Event::Start(Tag::CodeBlock(kind)) => {
                    let mut code = String::new();
                    for (event, _) in events.by_ref() {
                        match event {
                            Event::Text(text) => code.push_str(&text),
                            _ => break,
                        }
                    }
                    let info = match &kind {
                        CodeBlockKind::Fenced(info) => info,
                        CodeBlockKind::Indented => "",
                    };
                    self.code(info, &code);
                }
                Event::Start(Tag::BlockQuote(Some(kind))) => {
                    let (class, title) = alert(self.lang, kind);
                    self.open(
                        html! { div.alert.(class) { p.alert-title { (title) } } },
                        "</div>",
                    );
                }
                Event::End(TagEnd::BlockQuote(Some(_))) => {
                    self.out.push(Event::Html("</div>\n".into()));
                }
                Event::Start(Tag::Heading { level, .. }) => {
                    let anchor = self.anchors.remove(&range.start).unwrap_or_default();
                    heading = format!("{}{anchor}", self.ids);
                    named = self.numbered.contains(&anchor);
                    self.out.push(Event::Start(Tag::Heading {
                        level,
                        id: (!named).then(|| heading.clone().into()),
                        classes: Vec::new(),
                        attrs: Vec::new(),
                    }));
                }
                Event::End(end @ TagEnd::Heading(_)) => {
                    let label = say!(self.lang, wiki::link_to_heading);
                    self.html(html! { a.anchor name=[named.then_some(&heading)] href={ "#" (heading) } aria-label=(label) { "#" } });
                    self.out.push(Event::End(end));
                }
                Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    id,
                }) if dest_url.starts_with('#') => {
                    let (link_type, dest_url) = match self.within(&dest_url[1..]) {
                        // `[[#heading]]` names no page.
                        Some(found) => (LinkType::Inline, found.into()),
                        None => (link_type, dest_url),
                    };
                    self.out.push(Event::Start(Tag::Link {
                        link_type,
                        dest_url,
                        title,
                        id,
                    }));
                }
                Event::FootnoteReference(name) => self.refer(name),
                other => self.out.push(other),
            }
        }
    }

    /// A few tags stay, and only bare. All else is text.
    fn written_html(&mut self, html: &str) {
        let mut rest = html;
        let mut text = 0;
        while let Some(at) = rest[text..].find('<').map(|at| at + text) {
            let Some(tag) = allowed_tag(&rest[at..]) else {
                text = at + 1;
                continue;
            };
            let (before, after) = rest.split_at(at);
            if !before.is_empty() {
                self.out.push(written(before));
            }
            self.out.push(Event::Html(after[..tag].to_owned().into()));
            rest = &after[tag..];
            text = 0;
        }
        if !rest.is_empty() {
            self.out.push(written(rest));
        }
    }

    /// Of what is in it: it stays open through a live update that adds another before it.
    fn block_id(&mut self, text: &str) -> String {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        let hash = hasher.finish() >> 16;
        let same = self.blocks.entry(hash).or_insert(0);
        *same += 1;
        match same {
            1 => format!("{}code:{hash:x}", self.ids),
            same => format!("{}code:{hash:x}:{same}", self.ids),
        }
    }

    fn code(&mut self, info: &str, code: &str) {
        if info.trim() == "math" {
            return self.html(html! { p { (math::formula(code, true)) } });
        }
        if info.split([' ', '{']).next() == Some("mermaid") {
            return self.diagram(code);
        }
        let lang = self.lang;
        let lines = code.lines().count();
        let long = lines > FOLDED + 5;
        let id = self.block_id(code);
        let colours = code::highlight(info, code, &self.code);
        self.html(html! {
            div.copy.code.long[long] dir="ltr" {
                pre tabindex="0" { code { (colours) } }
                button type="button" id={ (id) ":copy" } data-done=(say!(lang, connect::copied)) {
                    (say!(lang, connect::copy))
                }
                // The stylesheet shows all of the code while it is open.
                @if long {
                    details id=(id) {
                        summary {
                            span.s { (say!(lang, wiki::show_all_lines, count = lines)) }
                            span.c { (say!(lang, wiki::show_fewer_lines)) }
                        }
                    }
                }
            }
        });
    }

    /// The text of one, which assets/diagram/draw.js puts the drawing over. Without it, that is what there is.
    fn diagram(&mut self, text: &str) {
        let lang = self.lang;
        let id = self.block_id(text);
        let draws = text.len() <= MAX_DIAGRAM;
        self.html(html! {
            figure.diagram[draws] data-failed=(say!(lang, wiki::diagram_failed)) data-larger=(say!(lang, wiki::diagram_larger))
                data-name=(say!(lang, wiki::diagram)) {
                @if !draws { p { (say!(lang, wiki::diagram_too_large)) } }
                details id=(id) open {
                    summary { (say!(lang, wiki::diagram_text)) }
                    div.copy.code dir="ltr" {
                        pre tabindex="0" { code { (text) } }
                        button type="button" id={ (id) ":copy" } data-done=(say!(lang, connect::copied)) {
                            (say!(lang, connect::copy))
                        }
                    }
                }
            }
        });
    }

    /// Where a link to a heading of the same text leads. GitHub's own way to write one works too.
    fn within(&self, name: &str) -> Option<String> {
        let name = decoded(name);
        let slug = slugify(&name);
        let found = [name, slug]
            .into_iter()
            .find(|name| self.taken.contains(name))?;
        Some(format!("#{}{found}", self.ids))
    }

    fn refer(&mut self, name: CowStr<'a>) {
        let known = self.numbers.get(&name).copied();
        if known.is_none() && !self.notes.contains_key(&name) {
            return self.out.push(written(&format!("[^{name}]")));
        }
        let number = known.unwrap_or(self.order.len() + 1);
        if known.is_none() {
            self.numbers.insert(name.clone(), number);
            self.order.push(name);
        }
        let ids = self.ids;
        let id = known.is_none().then(|| format!("{ids}fnref:{number}"));
        self.out.push(Event::InlineHtml(
            html! { sup { a name=[id] href={ "#" (ids) "fn:" (number) } { (number) } } }
                .into_string()
                .into(),
        ));
    }

    /// Adds the footnotes that the text refers to, from one of them on, and those that these refer to.
    fn reach(&self, from: usize, reached: &mut HashSet<CowStr<'a>>) {
        let mut next: Vec<_> = self.order[from..].to_vec();
        while let Some(name) = next.pop() {
            if let Some(note) = self.notes.get(&name)
                && reached.insert(name)
            {
                next.extend(note.iter().filter_map(|(event, _)| match event {
                    Event::FootnoteReference(name) => Some(name.clone()),
                    _ => None,
                }));
            }
        }
    }

    fn loose(&mut self, name: &str, mut note: Events<'a>) {
        let name = Event::InlineHtml(format!("[^{name}]: ").into());
        let within = matches!(note.first(), Some((Event::Start(Tag::Paragraph), _)));
        note.insert(usize::from(within), (name, 0..0));
        self.walk(note);
    }

    fn footnotes(&mut self) {
        if self.order.is_empty() {
            return;
        }
        self.out
            .push(Event::Html(r#"<ol class="footnotes">"#.into()));
        // One may refer to another, which then comes after.
        let mut at = 0;
        while let Some(name) = self.order.get(at).cloned() {
            at += 1;
            let ids = self.ids;
            self.open(html! { li { a name={ (ids) "fn:" (at) } {} } }, "</li>");
            let note = self.notes.remove(&name).unwrap_or_default();
            self.notes.insert(name, Vec::new());
            self.walk(note);
            let label = say!(self.lang, wiki::back_to_text);
            let back = html! { " " a href={ "#" (ids) "fnref:" (at) } aria-label=(label) { "↩" } };
            let last = self
                .out
                .pop_if(|event| *event == Event::End(TagEnd::Paragraph));
            self.out.push(Event::InlineHtml(back.into_string().into()));
            self.out.extend(last);
            self.out.push(Event::Html("</li>".into()));
        }
        self.out.push(Event::Html("</ol>".into()));
    }
}

fn written(html: &str) -> Event<'static> {
    Event::InlineHtml(format!("{WRITTEN}{html}").into())
}

/// The length of the tag that a text begins with, if it is one that people may write.
fn allowed_tag(text: &str) -> Option<usize> {
    // Not further than the longest, or a text of nothing but `<` would be read once for each.
    let end = text.bytes().take(12).position(|b| b == b'>')?;
    let name = tag_name(&text[..=end])?;
    let name = name.strip_prefix('/').unwrap_or(&name);
    ["br", "kbd", "sub", "sup", "details", "summary"]
        .contains(&name)
        .then_some(end + 1)
}

/// `details` or `/details`, if that tag is all there is.
fn tag_name(html: &str) -> Option<String> {
    let name = html.strip_prefix('<')?.strip_suffix('>')?;
    Some(name.trim_end_matches('/').trim_end().to_ascii_lowercase())
}

fn alert(lang: Language, kind: BlockQuoteKind) -> (&'static str, &'static str) {
    match kind {
        BlockQuoteKind::Note => ("note", say!(lang, wiki::alert_note)),
        BlockQuoteKind::Tip => ("tip", say!(lang, wiki::alert_tip)),
        BlockQuoteKind::Important => ("important", say!(lang, wiki::alert_important)),
        BlockQuoteKind::Warning => ("warning", say!(lang, wiki::alert_warning)),
        BlockQuoteKind::Caution => ("caution", say!(lang, wiki::alert_caution)),
    }
}

/// `%C3%A9` as `é`.
fn decoded(name: &str) -> String {
    let mut bytes = Vec::with_capacity(name.len());
    let mut rest = name.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let code = after
            .get(..2)
            .and_then(|code| std::str::from_utf8(code).ok());
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(byte) if first == b'%' => {
                bytes.push(byte);
                rest = &after[2..];
            }
            _ => {
                bytes.push(first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::events;
    use crate::Language::English;
    use crate::service::wiki::text::OPTIONS;

    /// They are looked up at every view: one by one, these took over eight seconds.
    #[test]
    fn many_footnotes_are_numbered_at_once() {
        let refers: String = (0..24_000).map(|n| format!("[^{n}] ")).collect();
        let notes: String = (0..24_000).map(|n| format!("[^{n}]: x\n\n")).collect();
        let text = format!("{refers}\n\n{notes}");
        let start = Instant::now();
        let shown = events(English, &text, OPTIONS, "").count();
        let took = start.elapsed();
        assert!(shown > 24_000 * 4, "{shown}");
        assert!(took < Duration::from_secs(5), "{took:?}");
    }
}
