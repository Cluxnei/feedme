//! One full-text index for every kind of content.
//!
//! SQLite splits words at spaces and folds the accents of Latin letters alone, so the words are made here (`fold`):
//! `search_words` gets them ready, with a space between two, and a query goes through the same. Excerpts are made here
//! too, from the text as it was written.

use std::ops::Range;
use std::time::Duration;

use pulldown_cmark::{BrokenLink, CodeBlockKind, Event, LinkType, Parser, Tag, TagEnd};
use rusqlite::{Connection, named_params};
use serde::{Serialize, Serializer};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use super::access::{Access, Actor, Role};
use super::attachments::SCHEME;
use super::query_all;
use super::wiki::formulas::escaped;
use super::wiki::text::{OPTIONS, without_accent};
use crate::db::WriteTx;
use crate::page::{Page, PageRequest};
use crate::time::Timestamp;
use crate::{App, Result};

/// What a module puts in the index for one of its subjects.
pub struct Entry<'a> {
    /// The subject type, as in the event log: `card`, `page`. A `comment` finds its card.
    pub kind: &'a str,
    pub subject_id: &'a str,
    pub title: &'a str,
    /// Plain text or markdown.
    pub body: &'a str,
}

impl WriteTx<'_> {
    /// Adds the subject to the workspace's index, or replaces its entry.
    pub fn index(&self, access: &Access, entry: Entry) -> Result<()> {
        let id: i64 = self
            .prepare_cached(
                "INSERT INTO search_entries (workspace_id, kind, subject_id, title, body, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (workspace_id, kind, subject_id) DO UPDATE
                 SET title = excluded.title, body = excluded.body, updated_at = excluded.updated_at
                 RETURNING id",
            )?
            .query_row(
                (
                    &access.workspace.id,
                    entry.kind,
                    entry.subject_id,
                    entry.title,
                    entry.body,
                    Timestamp::now(),
                ),
                |row| row.get(0),
            )?;
        self.prepare_cached("DELETE FROM search_pending WHERE id = ?1")?
            .execute([id])?;
        Words::of(entry.title, entry.body).keep(self, id)
    }

    pub fn unindex(&self, access: &Access, kind: &str, subject_id: &str) -> Result<()> {
        // A trigger takes its words out.
        self.execute(
            "DELETE FROM search_entries WHERE workspace_id = ?1 AND kind = ?2 AND subject_id = ?3",
            (&access.workspace.id, kind, subject_id),
        )?;
        Ok(())
    }
}

/// An entry as `search_words` has it.
struct Words {
    title: String,
    body: String,
    unseen: String,
}

impl Words {
    fn of(title: &str, body: &str) -> Self {
        let body = Plain::of(body);
        Self {
            title: fold(title).text,
            body: fold(&body.shown).text,
            unseen: fold(&body.unseen).text,
        }
    }

    fn keep(&self, connection: &Connection, id: i64) -> Result<()> {
        let sql = "INSERT OR REPLACE INTO search_words (rowid, title, body, unseen) VALUES (?1, ?2, ?3, ?4)";
        connection
            .prepare_cached(sql)?
            .execute((id, &self.title, &self.body, &self.unseen))?;
        Ok(())
    }
}

// ---- The entries from before search_words ----

/// How much is indexed at a time, in entries and in bytes of text, and how long others then have to write.
const BATCH: usize = 100;
const BATCH_BYTES: usize = 32 * 1024;
const PAUSE: Duration = Duration::from_millis(10);

/// Indexes the entries of `search_pending`, then empties the index of before. It makes their words without keeping
/// anyone from writing, writes little by little, and leaves an entry that changed meanwhile to `index`. What a stopped
/// server left undone is still pending.
pub fn catch_up(app: &App) -> Result<()> {
    loop {
        let batch = app.read(next_pending)?;
        if batch.is_empty() {
            break;
        }
        app.write(|tx| {
            let mut done = tx.prepare_cached("DELETE FROM search_pending WHERE id = ?1")?;
            for (id, words) in &batch {
                if done.execute([id])? == 1 {
                    words.keep(tx, *id)?;
                }
            }
            Ok(())
        })?;
        std::thread::sleep(PAUSE);
    }
    let emptied = app.read(|connection| {
        let sql = "SELECT NOT EXISTS (SELECT 1 FROM search_fts_docsize)";
        Ok(connection.query_row(sql, [], |row| row.get(0))?)
    })?;
    if emptied {
        return Ok(());
    }
    app.write(|tx| {
        tx.execute(
            "INSERT INTO search_fts (search_fts) VALUES ('delete-all')",
            [],
        )?;
        Ok(())
    })
}

fn next_pending(connection: &Connection) -> Result<Vec<(i64, Words)>> {
    let mut statement = connection.prepare_cached(
        "SELECT s.id, s.title, s.body FROM search_pending p JOIN search_entries s ON s.id = p.id
         ORDER BY p.id",
    )?;
    let mut rows = statement.query([])?;
    let (mut batch, mut bytes) = (Vec::new(), 0);
    while batch.len() < BATCH
        && bytes < BATCH_BYTES
        && let Some(row) = rows.next()?
    {
        let (title, body): (String, String) = (row.get(1)?, row.get(2)?);
        bytes += title.len() + body.len();
        batch.push((row.get(0)?, Words::of(&title, &body)));
    }
    Ok(batch)
}

// ---- Words ----

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    /// Between spaces or signs, as most languages write them.
    Word,
    /// Two characters that follow each other, where nothing is written between words. `東京都` is `東京`, `京都` and
    /// `都`, so that any part of it is a phrase, and a character alone the beginning of a pair.
    Pair,
    /// The last character of those, by itself.
    Last,
    /// The only one.
    Single,
}

#[derive(Debug)]
struct Word {
    kind: Kind,
    /// Where it is in `Folded::text`.
    folded: Range<usize>,
    /// Where it is in the text it was made from, with all marks of its letters.
    source: Range<usize>,
    /// Where the first character of a pair ends there.
    first: usize,
    /// Nothing is between it and the word before.
    joined: bool,
}

/// The words of a text, in the spelling that all others of the same word have too.
#[derive(Debug, Default)]
struct Folded {
    /// With a space between two.
    text: String,
    words: Vec<Word>,
    /// The last character where nothing is between words, until it is known what follows, whether it is the first,
    /// and whether it is joined to a word.
    waiting: Option<(char, Range<usize>, bool, bool)>,
}

impl Folded {
    fn push(
        &mut self,
        kind: Kind,
        folded: &[char],
        source: Range<usize>,
        first: usize,
        joined: bool,
    ) {
        if !self.text.is_empty() {
            self.text.push(' ');
        }
        let start = self.text.len();
        self.text.extend(folded);
        self.words.push(Word {
            kind,
            folded: start..self.text.len(),
            source,
            first,
            joined,
        });
    }

    /// A character of a script that writes nothing between words.
    fn unspaced(&mut self, c: char, source: Range<usize>, after_word: bool) {
        let Some((before, its, first, joined)) = self.waiting.take() else {
            self.waiting = Some((c, source, true, after_word));
            return;
        };
        let both = its.start..source.end;
        self.push(Kind::Pair, &[before, c], both, its.end, !first || joined);
        self.waiting = Some((c, source, false, false));
    }

    fn end_unspaced(&mut self) -> bool {
        let Some((c, source, first, joined)) = self.waiting.take() else {
            return false;
        };
        let kind = if first { Kind::Single } else { Kind::Last };
        let end = source.end;
        self.push(kind, &[c], source, end, !first || joined);
        true
    }

    fn word(&self, word: &Word) -> &str {
        &self.text[word.folded.clone()]
    }
}

fn fold(text: &str) -> Folded {
    let mut out = Folded::default();
    let mut in_word = false;
    let mut letter = String::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        // A letter with the marks that belong to it.
        let (mut end, mut last) = (start + c.len_utf8(), c);
        while let Some((at, next)) = chars.next_if(|(_, next)| belongs(last, *next)) {
            (end, last) = (at + next.len_utf8(), next);
        }
        if is_invisible(c) {
            continue;
        }
        if !c.is_alphanumeric() {
            out.end_unspaced();
            in_word = false;
            continue;
        }
        letter.clear();
        if c.is_ascii() && end == start + 1 {
            letter.push(c.to_ascii_lowercase());
        } else {
            fold_letter(&text[start..end], &mut letter);
        }
        let Some(first) = letter.chars().next() else {
            continue;
        };
        if is_unspaced(first) {
            for c in letter.chars() {
                out.unspaced(c, start..end, in_word);
            }
            in_word = false;
        } else if in_word && let Some(word) = out.words.last_mut() {
            out.text.push_str(&letter);
            word.folded.end = out.text.len();
            word.source.end = end;
        } else {
            let joined = out.end_unspaced();
            let folded: Vec<char> = letter.chars().collect();
            out.push(Kind::Word, &folded, start..end, end, joined);
            in_word = true;
        }
    }
    out.end_unspaced();
    out
}

/// Whether `c` is no character of its own after `before`: an accent, a vowel sign, the rest of a Korean syllable, the
/// voicing mark of a narrow kana, or a letter written under another in Khmer and Burmese.
fn belongs(before: char, c: char) -> bool {
    if c.is_ascii() {
        return false;
    }
    is_combining_mark(c)
        || is_invisible(c)
        || matches!(c, '\u{1160}'..='\u{11ff}' | '\u{d7b0}'..='\u{d7ff}' | '\u{ff9e}' | '\u{ff9f}')
        || matches!(before, '\u{17d2}' | '\u{1039}')
}

/// Hyphens that only say where a word may be broken, joiners and marks of direction: not seen, and often not known of.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'
    )
}

/// Chinese, Japanese, Thai, Lao, Burmese and Khmer. Not Korean, which has spaces.
fn is_unspaced(c: char) -> bool {
    matches!(
        c,
        '\u{e00}'..='\u{eff}'
            | '\u{1000}'..='\u{109f}'
            | '\u{1780}'..='\u{17ff}'
            | '\u{3005}'..='\u{3007}'
            | '\u{3040}'..='\u{312f}'
            | '\u{31a0}'..='\u{31bf}'
            | '\u{31f0}'..='\u{31ff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{20000}'..='\u{3ffff}'
    )
}

/// Adds a letter and its marks to `out` without what people leave out or write in another way: case, width, accents,
/// short vowels. What makes another letter of it in its language stays, such as the marks of `й` and `が`.
///
/// Addresses have rules of their own (`wiki::text::slugify`): those in use may not change, and they only have to be
/// readable. What both do to the letters of Europe is `without_accent`.
fn fold_letter(letter: &str, out: &mut String) {
    let mut only = letter.chars();
    if let (
        Some(c @ ('\u{3041}'..='\u{3096}' | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}')),
        None,
    ) = (only.next(), only.next())
    {
        out.push(c);
        return;
    }
    let mut folded = String::new();
    let mut base = ' ';
    for c in letter.nfkc().flat_map(char::to_lowercase).nfkd() {
        if !is_combining_mark(c) {
            base = c;
        }
        match c {
            '\u{306}' if matches!(base, 'и' | 'у') => folded.push(c),
            '\u{308}' if base == 'і' => folded.push(c),
            // Accents.
            '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' => {}
            // Of signs, and what chooses between two drawings of one.
            '\u{20d0}'..='\u{20ff}' | '\u{fe00}'..='\u{fe0f}' | '\u{fe20}'..='\u{fe2f}' => {}
            '\u{e0100}'..='\u{e01ef}' => {}
            // The short vowels of Arabic, its hamza over or under a letter, and what makes a word longer.
            '\u{610}'..='\u{61a}' | '\u{640}' | '\u{64b}'..='\u{65f}' | '\u{670}' => {}
            '\u{6d6}'..='\u{6ed}' => {}
            // The points of Hebrew.
            '\u{591}'..='\u{5c7}' => {}
            // Nukta, in Hindi and the scripts beside it.
            '\u{93c}' | '\u{9bc}' | '\u{a3c}' | '\u{abc}' | '\u{b3c}' => {}
            'ς' => folded.push('σ'),
            'ґ' => folded.push('г'),
            'þ' => folded.push_str("th"),
            'ٱ' => folded.push('ا'),
            'ى' | 'ی' => folded.push('ي'),
            'ک' => folded.push('ك'),
            'ة' => folded.push('ه'),
            // Candrabindu, for which many write anusvara.
            '\u{901}' => folded.push('\u{902}'),
            _ if let Some(digit) = digit(c) => folded.push(digit),
            _ if let Some(known) = without_accent(c) => folded.push_str(known),
            _ if c.is_alphanumeric() || is_combining_mark(c) => folded.push(c),
            _ => {}
        }
    }
    out.extend(folded.nfc());
}

/// The digits of Arabic, Persian, Hindi, Bengali, Thai, Lao, Burmese and Khmer.
fn digit(c: char) -> Option<char> {
    const ZEROS: [u32; 8] = [0x660, 0x6f0, 0x966, 0x9e6, 0xe50, 0xed0, 0x1040, 0x17e0];
    let zero = ZEROS
        .into_iter()
        .find(|zero| (*zero..zero + 10).contains(&u32::from(c)))?;
    char::from_digit(u32::from(c) - zero, 10)
}

// ---- What a text shows ----

/// Markdown without its marks.
#[derive(Default)]
struct Plain {
    shown: String,
    /// Where links lead, their titles, and the languages of code. An id is no word: it would match by accident.
    unseen: String,
}

impl Plain {
    fn of(markdown: &str) -> Self {
        let mut plain = Self::default();
        let read = escaped(markdown, OPTIONS);
        let markdown = read.text.as_ref();
        // Entries of up to 1.2 have `![shot]` where an image was.
        let mut image = |link: BrokenLink| {
            let at = link.span.start;
            let is_image = markdown[at..].starts_with("![") || markdown[..at].ends_with('!');
            is_image.then(|| ("".into(), "".into()))
        };
        let events = Parser::new_with_broken_link_callback(markdown, OPTIONS, Some(&mut image));
        // `[TODO]: fix` defines a link and shows nothing, even if its author did not mean that.
        let definitions = events.reference_definitions().iter();
        let mut definitions: Vec<_> = definitions.collect();
        definitions.sort_by_key(|(_, link)| link.span.start);
        for (label, link) in definitions {
            plain.keep_unseen(label);
            plain.keep_unseen(&link.dest);
            plain.keep_unseen(link.title.as_deref().unwrap_or_default());
        }
        for event in events {
            match event {
                // Tags are shown as they were typed, like the UI does.
                Event::Text(text)
                | Event::Code(text)
                | Event::Html(text)
                | Event::InlineHtml(text) => {
                    plain.shown += &text;
                }
                // As it was written.
                Event::InlineMath(latex) => plain.shown += &format!("${latex}$"),
                Event::DisplayMath(latex) => plain.shown += &format!("$${latex}$$"),
                Event::SoftBreak | Event::HardBreak | Event::Rule => plain.line(),
                Event::Start(tag) => plain.start(&tag),
                Event::End(
                    TagEnd::Emphasis
                    | TagEnd::Strong
                    | TagEnd::Strikethrough
                    | TagEnd::Link
                    | TagEnd::Image,
                ) => {}
                Event::End(TagEnd::TableCell) => plain.shown.push(' '),
                Event::End(_) => plain.line(),
                _ => {}
            }
        }
        plain
    }

    fn start(&mut self, tag: &Tag) {
        match tag {
            Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::TableCell => {}
            Tag::Link {
                link_type,
                dest_url,
                title,
                ..
            }
            | Tag::Image {
                link_type,
                dest_url,
                title,
                ..
            } => {
                // These show it.
                let same = matches!(
                    link_type,
                    LinkType::Autolink
                        | LinkType::Email
                        | LinkType::WikiLink { has_pothole: false }
                );
                for text in [dest_url, title] {
                    if !same {
                        self.keep_unseen(text);
                    }
                }
            }
            Tag::CodeBlock(kind) => {
                self.line();
                if let CodeBlockKind::Fenced(language) = kind {
                    self.keep_unseen(language);
                }
            }
            Tag::FootnoteDefinition(name) => {
                self.line();
                self.keep_unseen(name);
            }
            _ => self.line(),
        }
    }

    fn keep_unseen(&mut self, text: &str) {
        if !text.starts_with(SCHEME) {
            self.unseen += text;
            self.unseen.push(' ');
        }
    }

    fn line(&mut self) {
        if !self.shown.is_empty() && !self.shown.ends_with('\n') {
            self.shown.push('\n');
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Hit {
    pub kind: String,
    pub id: String,
    /// Of a page, which its commands and addresses take. None of anything else.
    pub slug: Option<String>,
    pub title: String,
    pub snippet: Snippet,
    pub updated_at: Timestamp,
}

/// An excerpt with the matched words marked. Plain text in JSON.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snippet(Vec<(bool, String)>);

impl Snippet {
    /// `text` with each match written `[like this]`, for sample data.
    pub fn sample(text: &str) -> Self {
        let pieces = text.split_inclusive(['[', ']']).map(|part| {
            let text = part.trim_end_matches(['[', ']']).to_owned();
            (part.ends_with(']'), text)
        });
        Self(pieces.filter(|(_, text)| !text.is_empty()).collect())
    }

    /// The pieces of the excerpt, and whether each is a match.
    pub fn parts(&self) -> impl Iterator<Item = (bool, &str)> {
        self.0.iter().map(|(found, text)| (*found, text.as_str()))
    }

    fn push(&mut self, found: bool, text: &str) {
        if !text.is_empty() {
            self.0.push((found, text.to_owned()));
        }
    }

    /// The part of a text where most of the phrases are, or its beginning if none is in it. It starts and ends with a
    /// whole word, or a whole character where words are not told apart.
    fn of(text: &str, query: &Query) -> Self {
        let doc = fold(text);
        let found = query.find_in(&doc);
        // What all words before each one take.
        let mut sums = vec![0];
        sums.extend(doc.words.iter().scan(0, |sum, word| {
            *sum += room(word, text);
            Some(*sum)
        }));
        let taken = |from: usize, to: usize| sums[to] - sums[from];

        let mut best = (0, 0, 0..0);
        for (at, one) in found.iter().enumerate() {
            let start = one.words.start;
            let (mut phrases, mut count, mut end) = (0u32, 0, one.words.end);
            for next in &found[at..] {
                if count > 0 && taken(start, next.words.end) > ROOM {
                    break;
                }
                phrases |= 1 << next.phrase;
                count += 1;
                end = end.max(next.words.end);
            }
            if (phrases.count_ones(), count) > (best.0, best.1) {
                best = (phrases.count_ones(), count, start..end);
            }
        }
        // What is left goes a third before and the rest after; then before, if the text ends.
        let Range { mut start, mut end } = best.2;
        let left = ROOM.saturating_sub(taken(start, end));
        let before = |start: &mut usize, end: usize, room: usize| {
            while *start > 0 && taken(*start - 1, end) <= room {
                *start -= 1;
            }
        };
        before(&mut start, end, ROOM - left + left / 3);
        // One word at least, however long it is.
        while end < doc.words.len() && (end == start || taken(start, end + 1) <= ROOM) {
            end += 1;
        }
        before(&mut start, end, ROOM);

        let mut out = Self::default();
        let whole = (start == 0, end == doc.words.len());
        let from = if whole.0 {
            0
        } else {
            doc.words[start].source.start
        };
        let to = if whole.1 {
            text.len()
        } else {
            doc.words[end - 1].source.end
        };
        let mut at = from + (text[from..to].len() - text[from..to].trim_start().len());
        let to = at + text[at..to].trim_end().len();
        if !whole.0 {
            out.push(false, "…");
        }
        // Words overlap where nothing is between them, and so do phrases.
        let mut marks = found.into_iter().map(|one| one.source).peekable();
        while let Some(mut mark) = marks.next() {
            while let Some(next) = marks.next_if(|next| next.start <= mark.end) {
                mark.end = mark.end.max(next.end);
            }
            let (start, end) = (mark.start.max(at), mark.end.min(to));
            if start < end {
                out.push(false, &text[at..start]);
                out.push(true, &text[start..end]);
                at = end;
            }
        }
        out.push(false, &text[at..to]);
        if !whole.1 {
            out.push(false, "…");
        }
        out
    }
}

/// How long an excerpt is: 24 words, or 72 characters where words are not told apart.
const ROOM: usize = 72;

/// What a word takes of it.
fn room(word: &Word, text: &str) -> usize {
    match word.kind {
        Kind::Word => match text[word.source.clone()].len() {
            0..=15 => 3,
            _ => (text[word.source.clone()].chars().count() / 4).max(3),
        },
        _ => 1,
    }
}

impl Serialize for Snippet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let text: String = self.parts().map(|(_, text)| text).collect();
        serializer.serialize_str(&text)
    }
}

// ---- Queries ----

/// Words that follow each other: one, or what somebody typed without a space where nothing is between words.
struct Phrase {
    words: Range<usize>,
    /// The last word may go on.
    unfinished: bool,
}

/// How much of a query is looked at. Nobody types more, and each word is a search of its own.
const MAX_PHRASES: usize = 16;
const MAX_WORDS: usize = 128;
/// How many places in a text an excerpt is chosen from.
const MAX_PLACES: usize = 1000;

/// What somebody typed: every phrase must match, the last one as a prefix.
pub(super) struct Query {
    folded: Folded,
    phrases: Vec<Phrase>,
    /// What `search_words` is asked.
    pub words: String,
    /// What the index of before is asked for the entries that are still pending.
    pub former: String,
}

/// Where a phrase is in a text.
struct Found {
    phrase: usize,
    words: Range<usize>,
    source: Range<usize>,
}

impl Query {
    /// None if there is no word in it.
    pub fn new(query: &str) -> Option<Self> {
        let folded = fold(query);
        let count = folded.words.len().min(MAX_WORDS);
        let mut typed: Vec<Range<usize>> = Vec::new();
        for (at, word) in folded.words[..count].iter().enumerate() {
            match typed.last_mut() {
                Some(words) if word.joined => words.end = at + 1,
                _ => typed.push(at..at + 1),
            }
        }
        let mut phrases: Vec<Phrase> = Vec::new();
        let mut last = 0;
        for mut words in typed {
            // The pair before it says so already, and the text may go on.
            if folded.words[words.end - 1].kind == Kind::Last {
                words.end -= 1;
            }
            // Typed again, it asks for nothing more.
            let texts = |words: &Range<usize>| {
                let words = folded.words[words.clone()].iter();
                words.map(|word| folded.word(word))
            };
            let same = |phrase: &Phrase| texts(&phrase.words).eq(texts(&words));
            if let Some(at) = phrases.iter().position(same) {
                last = at;
                continue;
            }
            if phrases.len() == MAX_PHRASES {
                break;
            }
            last = phrases.len();
            phrases.push(Phrase {
                unfinished: folded.words[words.end - 1].kind == Kind::Single,
                words,
            });
        }
        let phrase = phrases.get_mut(last)?;
        phrase.unfinished |= folded.words[phrase.words.end - 1].kind == Kind::Word;
        // In quotes, so FTS5's own syntax is never interpreted.
        let phrase = |phrase: &Phrase| {
            let words = &folded.words[phrase.words.clone()];
            let words: Vec<&str> = words.iter().map(|word| folded.word(word)).collect();
            let more = if phrase.unfinished { "*" } else { "" };
            format!("\"{}\"{more}", words.join(" "))
        };
        let words: Vec<String> = phrases.iter().map(phrase).collect();
        Some(Self {
            words: words.join(" "),
            former: former(query),
            phrases,
            folded,
        })
    }

    /// The first places where a phrase is, in order, and at most `MAX_PLACES`.
    fn find_in(&self, doc: &Folded) -> Vec<Found> {
        let mut found = Vec::new();
        for start in 0..doc.words.len() {
            for (at, phrase) in self.phrases.iter().enumerate() {
                let asked = &self.folded.words[phrase.words.clone()];
                let Some(words) = doc.words.get(start..start + asked.len()) else {
                    continue;
                };
                let last = asked.len() - 1;
                let same = words
                    .iter()
                    .zip(asked)
                    .enumerate()
                    .all(|(at, (word, asked))| {
                        let (word, asked) = (doc.word(word), self.folded.word(asked));
                        word == asked || at == last && phrase.unfinished && word.starts_with(asked)
                    });
                if !same {
                    continue;
                }
                // Of a pair that was found by its first character, only that one.
                let end = match (asked[last].kind, words[last].kind) {
                    (Kind::Single, Kind::Pair) => words[last].first,
                    _ => words[last].source.end,
                };
                found.push(Found {
                    phrase: at,
                    words: start..start + asked.len(),
                    source: words[0].source.start..end,
                });
                if found.len() == MAX_PLACES {
                    return found;
                }
            }
        }
        found
    }
}

/// The query for `search_fts`, which splits and folds words itself.
fn former(query: &str) -> String {
    let words: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(MAX_PHRASES)
        .map(|word| format!("\"{word}\""))
        .collect();
    match words.is_empty() {
        true => "\"\"".into(),
        false => words.join(" ") + "*",
    }
}

/// The entries of all workspaces where every phrase is, by `Query::words` and `Query::former`. The unary + keeps SQLite
/// from asking the index of before once for each pending entry, which takes seconds.
pub(super) const MATCHING: &str = "
    SELECT rowid AS id FROM search_words WHERE search_words MATCH :words
    UNION ALL
    SELECT rowid FROM search_fts
    WHERE search_fts MATCH :former AND +rowid IN (SELECT id FROM search_pending)";

const SEARCH: &str = "WITH matches (id, rank) AS MATERIALIZED (
         SELECT rowid, bm25(search_words, 8.0, 1.0, 1.0) FROM search_words WHERE search_words MATCH :words
         UNION ALL
         SELECT rowid, bm25(search_fts, 8.0, 1.0) FROM search_fts
         WHERE search_fts MATCH :former AND +rowid IN (SELECT id FROM search_pending)
     ), found AS (
         SELECT m.id, m.rank, s.updated_at, iif(cc.id IS NULL, s.kind, 'card') AS kind,
                coalesce(cc.card_id, s.subject_id) AS subject_id
         FROM matches m JOIN search_entries s ON s.id = m.id
         LEFT JOIN card_comments cc ON s.kind = 'comment' AND cc.id = s.subject_id
         WHERE s.workspace_id = :workspace
     ), best AS (
         SELECT *, row_number() OVER (PARTITION BY kind, subject_id ORDER BY rank, id) AS n
         FROM found WHERE :kind IS NULL OR kind = :kind
     ), page AS MATERIALIZED (
         -- A text takes long to read: only of what is shown.
         SELECT kind, subject_id, id, rank, updated_at FROM best
         WHERE n = 1 ORDER BY rank, id LIMIT :limit OFFSET :offset
     )
     SELECT p.kind, p.subject_id, s.title,
            (SELECT body FROM search_entries WHERE id = p.id),
            max(p.updated_at, s.updated_at),
            (SELECT slug FROM pages WHERE p.kind = 'page' AND id = p.subject_id)
     FROM page p JOIN search_entries s
       ON s.workspace_id = :workspace AND s.kind = p.kind AND s.subject_id = p.subject_id
     ORDER BY p.rank, p.id";

/// Best match first. A query with no words finds nothing. Of a card and its comments, only the one that
/// matches best, as the card.
pub fn search(
    app: &App,
    actor: &Actor,
    slug: &str,
    query: &str,
    kind: Option<&str>,
    page: &PageRequest,
) -> Result<Page<Hit>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        // Ranks are not stable keys, so this cursor is an offset.
        let offset = page.after::<u32>()?.unwrap_or(0);
        let rows = match Query::new(query) {
            None => Vec::new(),
            Some(asked) => query_all(
                connection,
                SEARCH,
                named_params! {
                    ":words": asked.words,
                    ":former": asked.former,
                    ":workspace": access.workspace.id,
                    ":kind": kind,
                    ":limit": page.fetch(),
                    ":offset": offset,
                },
                |row| {
                    Ok(Hit {
                        kind: row.get(0)?,
                        id: row.get(1)?,
                        title: row.get(2)?,
                        snippet: Snippet::of(&Plain::of(row.get_ref(3)?.as_str()?).shown, &asked),
                        updated_at: row.get(4)?,
                        slug: row.get(5)?,
                    })
                },
            )?,
        };
        Ok(Page::build(rows, page, |_| offset + page.limit() as u32))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::plan_of;
    use crate::service::wiki::MAX_BODY;

    #[test]
    fn texts_are_read_only_for_what_is_shown() {
        let plan = plan_of(SEARCH);
        let page = plan.find("MATERIALIZE page").expect(&plan);
        let text = plan.find("CORRELATED SCALAR SUBQUERY").expect(&plan);
        assert!(page < text, "{plan}");
    }

    #[test]
    fn the_index_of_before_is_asked_once() {
        for sql in [SEARCH, MATCHING] {
            let plan = plan_of(sql);
            // With `:=M` it is asked again for each rowid.
            let once = "SCAN search_fts VIRTUAL TABLE INDEX 0:M";
            assert!(plan.contains(once), "{plan}");
        }
    }

    fn words(query: &str) -> Option<String> {
        Query::new(query).map(|query| query.words)
    }

    #[test]
    fn fts_syntax_is_never_interpreted() {
        for (query, asked) in [
            ("foo\" OR (bar*", Some(r#""foo" "or" "bar"*"#)),
            ("FEE-12", Some(r#""fee" "12"*"#)),
            ("  -- \"\" ", None),
            // The pairs of a phrase, and one character as the beginning of a pair.
            ("東京都 庁", Some(r#""東京 京都" "庁"*"#)),
            ("第3章", Some(r#""第 3 章"*"#)),
            ("FEE案件 x", Some(r#""fee 案件" "x"*"#)),
            // What is typed twice is asked once, and may go on if it does in one of them.
            ("Foo bar foo", Some(r#""foo"* "bar""#)),
            ("東京 東京都 東京", Some(r#""東京" "東京 京都""#)),
        ] {
            assert_eq!(words(query).as_deref(), asked, "{query}");
        }
        assert_eq!(former("a-b"), r#""a" "b"*"#);
        // However much somebody pastes.
        assert!(words(&"京都".repeat(10_000)).unwrap().len() < 1_100);
        assert_eq!(words(&"a ".repeat(10_000)).unwrap(), r#""a"*"#);
        let repeated = "a ".repeat(MAX_PHRASES) + "b";
        assert_eq!(words(&repeated).unwrap(), r#""a" "b"*"#);
        let many: Vec<String> = (0..100).map(|n| n.to_string()).collect();
        let many = words(&many.join(" ")).unwrap();
        assert_eq!(many.split(' ').count(), MAX_PHRASES);
        assert!(many.ends_with(r#" "15"*"#), "{many}");
    }

    #[test]
    fn letters_are_folded_and_known_by_their_place() {
        for (text, folded) in [
            ("Größe ŁÓDŹ İI ı", "grosse lodz ii i"),
            // Composed or not, and what is another letter.
            (
                "ёлка е\u{308}лка мой мо\u{438}\u{306} її",
                "елка елка мой мой її",
            ),
            ("Άνοιξης ΆΝΟΙΞΗΣ", "ανοιξησ ανοιξησ"),
            ("がｶﾞ か\u{3099}", "がガ ガ が"),
            ("한글 \u{1112}\u{1161}\u{11ab}", "한글 한"),
            ("m² ½ ﬁn ＦＥＥ１２", "m2 12 fin fee12"),
            ("co\u{ad}operate مـــن ١٢ ३", "cooperate من 12 3"),
            ("1\u{fe0f}\u{20e3} 🎉 \u{301}", "1"),
        ] {
            assert_eq!(fold(text).text, folded, "{text}");
        }
        let text = "Ação e\u{301}  東\u{e0100}京";
        let words = fold(text);
        let places: Vec<&str> = words
            .words
            .iter()
            .map(|w| &text[w.source.clone()])
            .collect();
        assert_eq!(places, ["Ação", "e\u{301}", "東\u{e0100}京", "京"]);
    }

    #[test]
    fn a_text_is_shown_without_its_marks() {
        let plain = Plain::of(
            "# T *a*\n\n- **b**c [d](https://e.example/f \"g\")\n- [x] h\n\n| i | j |\n|---|---|\n| k | `l*` |\n\n\
             ```rust\nm\n```\n![n](attachment:0197) ![o] [p] [[q|r]] <b>\\*",
        );
        assert_eq!(
            plain.shown,
            "T a\nbc d\nh\ni j \nk l* \nm\nn o [p] r <b>*\n"
        );
        let unseen: Vec<&str> = plain.unseen.split_whitespace().collect();
        assert_eq!(unseen, ["https://e.example/f", "g", "rust", "q"]);
    }

    #[test]
    fn formulas_and_diagrams_are_found_as_they_were_written() {
        let text = "Waits $2^n$ seconds, from $5-$10 a month[^why].\n\n$$\\frac{total}{n}$$\n\n\
                    ```mermaid\nflowchart TD\n  A[Claim a card] --> B\n```\n\n[^why]: Measured.\n";
        let plain = Plain::of(text);
        assert_eq!(
            plain.shown,
            "Waits $2^n$ seconds, from $5-$10 a month.\n$$\\frac{total}{n}$$\n\
             flowchart TD\n  A[Claim a card] --> B\nMeasured.\n"
        );
        let unseen: Vec<&str> = plain.unseen.split_whitespace().collect();
        assert_eq!(unseen, ["mermaid", "why"]);
        for (query, around) in [
            ("total", "frac{total}{n}"),
            ("claim", "A[Claim a card]"),
            ("month", "$5-$10 a month"),
        ] {
            let snippet = Snippet::of(&plain.shown, &Query::new(query).unwrap());
            let excerpt: String = snippet.parts().map(|(_, text)| text).collect();
            assert!(excerpt.contains(around), "{query}: {excerpt}");
        }
    }

    #[test]
    fn a_line_that_defines_a_link_is_found() {
        let plain = Plain::of("Text\n\n[TODO]: fix \"soon\"\n[shot]: attachment:0197\n");
        assert_eq!(plain.shown, "Text\n");
        let unseen: Vec<&str> = plain.unseen.split_whitespace().collect();
        assert_eq!(unseen, ["TODO", "fix", "soon", "shot"]);
    }

    #[test]
    fn a_word_longer_than_an_excerpt_is_shown_whole() {
        let excerpt = |text: &str, query: &str| -> String {
            let snippet = Snippet::of(text, &Query::new(query).unwrap());
            snippet.parts().map(|(_, text)| text).collect()
        };
        let long = "a1".repeat(500);
        // Found in it, beside it, and only in the title or where a link leads.
        for query in ["a1a1", "end", "elsewhere"] {
            assert_eq!(excerpt(&long, query), long);
        }
        let text = format!("{long} end");
        assert_eq!(excerpt(&text, "elsewhere"), format!("{long}…"));
        assert_eq!(excerpt(&text, "a1a1"), format!("{long}…"));
        assert_eq!(excerpt(&text, "end"), "…end");
        assert_eq!(excerpt(&format!("start {long}"), "elsewhere"), "start…");
    }

    #[test]
    fn an_excerpt_is_where_most_of_the_words_are() {
        let marked = |text: &str, query: &str| -> String {
            let snippet = Snippet::of(text, &Query::new(query).unwrap());
            let piece = |(found, text): (bool, &str)| {
                if found {
                    format!("[{text}]")
                } else {
                    text.to_owned()
                }
            };
            snippet.parts().map(piece).collect()
        };
        let far = format!("um {} um dois {}", "x ".repeat(100), "y ".repeat(100));
        let excerpt = marked(&far, "um dois");
        assert!(
            excerpt.starts_with("…x x") && excerpt.contains(" [um] [dois] y"),
            "{excerpt}"
        );
        assert!(excerpt.ends_with(" y…"), "{excerpt}");
        assert_eq!(excerpt.split_whitespace().count(), 24);
        assert_eq!(marked(" one two \n", "three"), "one two");
        assert_eq!(marked("🎉", "three"), "🎉");
        assert_eq!(marked("", "three"), "");
        // The end of the text gives its room to what is before.
        assert_eq!(
            marked(&format!("{}z", "x ".repeat(100)), "z")
                .split(' ')
                .count(),
            24
        );
        let long = "語".repeat(500);
        assert_eq!(
            marked(&format!("{long}東京{long}"), "東京").chars().count(),
            // As many pairs as there is room for, which are one character more, and two signs at each side.
            73 + 4
        );
        // As many characters as the longest query has.
        assert!(marked(&long, &long).starts_with('['));
    }

    #[test]
    fn an_excerpt_is_chosen_among_the_first_places() {
        let excerpt = |text: &str, query: &str| {
            let query = Query::new(query).unwrap();
            let places = query.find_in(&fold(text)).len();
            (query.phrases.len(), places, Snippet::of(text, &query))
        };
        // One word typed many times.
        let text = "a ".repeat(MAX_BODY / 2);
        let (phrases, places, snippet) = excerpt(&text, &"a ".repeat(16));
        assert_eq!((phrases, places), (1, MAX_PLACES));
        let mut shown = vec![(true, "a"); 47];
        shown
            .iter_mut()
            .skip(1)
            .step_by(2)
            .for_each(|part| *part = (false, " "));
        shown.push((false, "…"));
        assert_eq!(snippet.parts().collect::<Vec<_>>(), shown);

        // Phrases that are not the same, and are all in the same places.
        let text = "東".repeat(MAX_BODY / "東".len());
        let query: Vec<String> = (2..16).map(|length| "東".repeat(length)).collect();
        let (phrases, places, snippet) = excerpt(&text, &query.join(" "));
        assert_eq!((phrases, places), (14, MAX_PLACES));
        let shown = "東".repeat(ROOM + 1);
        let parts: Vec<_> = snippet.parts().collect();
        assert_eq!(parts, [(true, shown.as_str()), (false, "…")]);
    }

    #[test]
    fn snippet_parts() {
        let snippet = Snippet::sample("a [b] c [d]");
        let parts: Vec<_> = snippet.parts().collect();
        assert_eq!(
            parts,
            [(false, "a "), (true, "b"), (false, " c "), (true, "d")]
        );
    }
}
