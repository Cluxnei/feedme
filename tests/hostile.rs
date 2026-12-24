//! What anybody can send, made up at random from the pieces that such parsers trip over: markdown, images, cursors
//! and searches. The rounds are the same in every run. A failure prints its input, and FEEDME_HOSTILE_ROUNDS=100000
//! looks further than CI does.

mod common;

use std::collections::BTreeSet;
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use common::World;
use feedme::Language;
use feedme::service::Role;
use feedme::service::attachments::Upload;
use feedme::service::board::mentions;
use feedme::service::wiki::text;
use feedme::ui::markdown::{CitedCard, FileLink, PageLink, markdown_of_workspace};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use serde_json::{Value, json};

/// xorshift: numbers that are the same on every machine, which is all that is asked of them.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }

    fn of<'a, T>(&mut self, list: &'a [T]) -> &'a T {
        &list[self.below(list.len())]
    }

    fn text(&mut self, pieces: &[&str], most: usize) -> String {
        (0..=self.below(most)).map(|_| *self.of(pieces)).collect()
    }
}

fn rounds(usual: usize) -> usize {
    let wanted = std::env::var("FEEDME_HOSTILE_ROUNDS").ok();
    wanted.map_or(usual, |rounds| rounds.parse().unwrap())
}

const MARKDOWN: &[&str] = &[
    "CAS-4",
    " CAS-5 ",
    "-6",
    "\n\n# Title\n\n",
    "<details>",
    "</details>",
    "<summary>",
    "<kbd>",
    "</kbd>",
    "<sup>",
    "<br>",
    "[^1]",
    "\n\n[^1]: ",
    "\n\n> [!NOTE]\n> ",
    "$",
    "$$",
    "\\frac{",
    "}",
    "\\href{javascript:x}{",
    "\\text{",
    "\n```mermaid\n",
    "\n```rust\n",
    "\n```math\n",
    "#title",
    "\n\n## Part\n",
    "\n\n### Part\n",
    "\nTitle\n===\n",
    "\n",
    "\n\n",
    "    ",
    "\t",
    " ",
    "# ",
    "## ",
    "> ",
    "- ",
    "- [x] ",
    "1. ",
    "```",
    "~~~",
    "`",
    "``",
    "*",
    "**",
    "_",
    "~~",
    "[",
    "]",
    "(",
    ")",
    "![",
    "](",
    "[[",
    "]]",
    "|",
    "|---|",
    "\\",
    "&lt;",
    "&#x3c;",
    "&#0;",
    "<",
    ">",
    "<!--",
    "-->",
    "<![CDATA[",
    "\"",
    "'",
    "\0",
    "\u{202e}",
    "é",
    "🚀",
    "a",
    "word",
    "javascript:alert(1)",
    "JaVaScRiPt&#58;x",
    "data:text/html,<script>",
    "attachment:",
    "attachment:known",
    "attachment:none",
    "https://evil.example/x.png",
    "//evil.example",
    "/w/casa/files/",
    "<script>alert(1)</script>",
    "<img src=x onerror=alert(1)>",
    "<svg/onload=x>",
    "<a href='javascript:x'>",
    "<style>*{}</style>",
    "<iframe src=//evil.example>",
    "<math><mtext><table><mglyph>",
    "<form action=/logout>",
    "<input autofocus onfocus=x>",
    "</div></article>",
    "[x](javascript:x)",
    "[x]: javascript:x",
    "![x](https://evil.example/x.png)",
    "[[page]]",
    "[[page|",
    "[[gone]]",
    "\" onclick=\"x",
    "<https://a.example>",
];

/// The tags of what the sanitizer wrote, where every `<` that is not one is escaped.
fn tags(html: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut tags = Vec::new();
    for part in html.split('<').skip(1) {
        let mut quoted = false;
        let end = part.find(|c| {
            quoted ^= c == '"';
            c == '>' && !quoted
        });
        let tag = &part[..end.expect("a tag ends")];
        let (name, mut rest) = tag.split_once(' ').unwrap_or((tag, ""));
        let mut attributes = Vec::new();
        while let Some((name, after)) = rest.split_once("=\"") {
            let (value, after) = after.split_once('"').expect("a value ends");
            attributes.push((name.trim().to_owned(), value.to_owned()));
            rest = after;
        }
        tags.push((name.to_owned(), attributes));
    }
    tags
}

const ALLOWED: &[&str] = &[
    "button",
    "details",
    "kbd",
    "link",
    "math",
    "mfrac",
    "mi",
    "mn",
    "mo",
    "mover",
    "mpadded",
    "mphantom",
    "mprescripts",
    "mroot",
    "mrow",
    "mspace",
    "msqrt",
    "mstyle",
    "msub",
    "msubsup",
    "msup",
    "mtable",
    "mtd",
    "mtext",
    "mtr",
    "munder",
    "munderover",
    "mmultiscripts",
    "ms",
    "merror",
    "figure",
    "sub",
    "summary",
    "sup",
    "a",
    "blockquote",
    "br",
    "code",
    "del",
    "div",
    "em",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "img",
    "input",
    "li",
    "ol",
    "p",
    "pre",
    "span",
    "strong",
    "table",
    "tbody",
    "td",
    "th",
    "thead",
    "tr",
    "ul",
];

/// The scheme that a browser sees in an address, if it is not a relative one: it skips what cannot be seen.
fn scheme(address: &str) -> Option<String> {
    let seen: String = address.chars().filter(|c| *c > ' ').collect();
    let (scheme, _) = seen.split_once(':')?;
    let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    named.then(|| scheme.to_owned())
}

/// Why this is not safe to show, if it is not.
fn unsafe_html(html: &str) -> Option<String> {
    let mut open = Vec::new();
    for (name, attributes) in tags(html) {
        if let Some(name) = name.strip_prefix('/') {
            if open.pop().as_deref() != Some(name) {
                return Some(format!("</{name}> closes something else"));
            }
            continue;
        }
        if !ALLOWED.contains(&name.as_str()) {
            return Some(format!("<{name}>"));
        }
        for (attribute, value) in &attributes {
            let value = value.replace("&amp;", "&").to_lowercase();
            let fine = match (name.as_str(), attribute.as_str()) {
                ("a", "href") => scheme(&value)
                    .is_none_or(|scheme| matches!(scheme.as_str(), "http" | "https" | "mailto")),
                // Another address would tell its server who reads this.
                ("img", "src") => value.starts_with("/w/casa/files/"),
                ("input", "type") => value == "checkbox",
                ("link", "rel") => value == "stylesheet",
                ("link", "href") => value.starts_with("/assets/rich.css?"),
                // Of a heading, a footnote or code: the name that a link to it has.
                ("a", "name") | (_, "id") => value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-:".contains(c)),
                (_, name) => {
                    !name.starts_with("on") && !matches!(name, "style" | "srcset" | "action")
                }
            };
            if !fine {
                return Some(format!("<{name} {attribute}=\"{value}\">"));
            }
        }
        if !matches!(name.as_str(), "br" | "hr" | "img" | "input" | "link") {
            open.push(name);
        }
    }
    (!open.is_empty()).then(|| format!("{open:?} never close, and take in what comes after"))
}

fn render(source: &str) -> String {
    let page = |name: &str| {
        (name == "page").then(|| PageLink {
            href: "/w/casa/wiki/page".into(),
            title: "<b>\"A page\"</b>".into(),
        })
    };
    // There is one for every key.
    let card = |key: &str| {
        Some(CitedCard {
            href: format!("/w/casa/cards/{key}"),
            label: format!("{key} \"><script> onclick=x"),
            done: true,
        })
    };
    let file = |id: &str| {
        (id == "known").then(|| FileLink {
            href: "/w/casa/files/known".into(),
            name: "\"><script>.png".into(),
            size: "1 KB".into(),
            image: Some((1, 1)),
        })
    };
    markdown_of_workspace(
        Language::English,
        source,
        "",
        page,
        card,
        "/w/casa/files/",
        file,
    )
    .into_string()
}

#[test]
fn no_markdown_becomes_markup_that_does_something() {
    // The check itself finds what it is for.
    for bad in [
        "<a href=\"java\tscript:x\"></a>",
        "<script>",
        "<p onclick=\"x\"></p>",
        "<img src=\"https://x\">",
        "<a href=\"javascript:x\"></a>",
        "<div>",
        "</div>",
    ] {
        assert!(unsafe_html(bad).is_some(), "{bad}");
    }
    let mut random = Random(0x5eed);
    let (mut links, mut cards) = (0, 0);
    for _ in 0..rounds(4000) {
        let source = random.text(MARKDOWN, 40);
        let html = render(&source);
        if let Some(why) = unsafe_html(&html) {
            panic!("{why}\n\nfrom {source:?}\n\nin {html}");
        }
        // What the page links is what the database keeps.
        let linked: BTreeSet<&str> = html
            .split("href=\"/w/casa/cards/")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .collect();
        let kept = mentions::cited(&source);
        let kept: BTreeSet<&str> = kept.iter().map(String::as_str).collect();
        assert_eq!(linked, kept, "{source:?}\n\nin {html}");
        cards += kept.len();
        links += html.matches("<a ").count() + html.matches("<img ").count();
    }
    assert!(links > 500, "the pieces make no links any more: {links}");
    assert!(cards > 500, "nor mention cards: {cards}");
}

/// As many as a page holds, under a heading that takes half of it, which each one's address is made of.
#[test]
fn a_page_of_nothing_but_folded_parts_is_shown() {
    let part = "<details>\n\n</details>\n\n";
    let text = format!("# {}\n\n{}", "x".repeat(256 * 1024), part.repeat(11_000));
    let start = Instant::now();
    let html = render(&text);
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(html.matches("<details id=").count(), 11_000);
}

/// As many footnotes as a page holds.
#[test]
fn a_page_of_nothing_but_footnotes_is_shown() {
    const MOST: usize = 512 * 1024;
    let write = |count: usize| {
        let refers: String = (0..count).map(|n| format!("[^{n}] ")).collect();
        let notes: String = (0..count).map(|n| format!("[^{n}]: x\n\n")).collect();
        (format!("{refers}\n\n{notes}"), notes)
    };
    let (all, loose) = write(24_000);
    assert!(
        all.len() < MOST && all.len() > MOST * 9 / 10,
        "{}",
        all.len()
    );
    // There, its place, and back. How long the lookups take is a test of `ui::markdown::rich`.
    for (text, links) in [(all, 72_000), (loose, 0)] {
        assert_eq!(render(&text).matches("<a ").count(), links);
    }
}

#[test]
fn the_parts_of_a_page_are_found_and_changed_where_they_are() {
    let mut random = Random(0xb00c);
    let mut sections = 0;
    for _ in 0..rounds(4000) {
        let body = random.text(MARKDOWN, 60);
        text::links(&body);
        for heading in text::outline(&body) {
            let (found, content) = text::section(&body, &heading.anchor)
                .unwrap_or_else(|e| panic!("#{} of the outline: {e:?}\n{body:?}", heading.anchor));
            assert_eq!(found.anchor, heading.anchor, "{body:?}");
            assert_eq!(content.chars().count(), heading.size, "{body:?}");
            // What is before and after the section stays, to the letter. Only blank lines around it may go.
            let changed = text::replace_section(&body, &heading.anchor, "NEW").unwrap();
            let (changed, content) = (changed.replace('\n', ""), content.replace('\n', ""));
            let (before, after) = changed.split_once("NEW").expect("the new text");
            let whole = format!("{before}{content}{after}");
            assert_eq!(
                whole,
                body.replace('\n', ""),
                "#{} of {body:?}",
                heading.anchor
            );
            sections += 1;
        }
        let slug = text::slugify(&body);
        assert_eq!(text::slugify(&slug), slug, "{body:?}");
        assert!(
            slug.len() <= 64 && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "{slug:?}"
        );
    }
    assert!(
        sections > 500,
        "the pieces make no sections any more: {sections}"
    );
}

// ---- Images ----

const SECRET: &[u8] = b"GPS 48.8583N 2.2944E";

/// A small image of each format, with something that it says about where it was taken.
fn photos() -> Vec<Vec<u8>> {
    let image = DynamicImage::ImageRgba8(RgbaImage::from_fn(9, 7, |x, y| {
        Rgba([x as u8 * 20, y as u8 * 30, 90, 255])
    }));
    let encode = |format| {
        let mut bytes = Cursor::new(Vec::new());
        match format {
            ImageFormat::Jpeg => image.to_rgb8().write_to(&mut bytes, format).unwrap(),
            _ => image.write_to(&mut bytes, format).unwrap(),
        }
        bytes.into_inner()
    };
    let mut jpeg = encode(ImageFormat::Jpeg);
    let exif = [b"Exif\0\0II*\0\x08\0\0\0\0\0".as_slice(), SECRET].concat();
    let length = (exif.len() as u16 + 2).to_be_bytes();
    jpeg.splice(2..2, [&[0xff, 0xe1], length.as_slice(), &exif].concat());
    let mut png = encode(ImageFormat::Png);
    // After the header. Its checksum is wrong, which readers of a chunk they skip do not look at.
    let text = [
        &(SECRET.len() as u32).to_be_bytes(),
        b"tEXt".as_slice(),
        SECRET,
        &[0; 4],
    ]
    .concat();
    png.splice(33..33, text);
    let mut webp = encode(ImageFormat::WebP);
    webp.extend(
        [
            b"EXIF".as_slice(),
            &(SECRET.len() as u32).to_le_bytes(),
            SECRET,
        ]
        .concat(),
    );
    let size = (webp.len() as u32 - 8).to_le_bytes();
    webp[4..8].copy_from_slice(&size);
    let mut gif = encode(ImageFormat::Gif);
    let end = gif.len() - 1;
    gif.splice(
        end..end,
        [&[0x21, 0xfe, SECRET.len() as u8], SECRET, &[0]].concat(),
    );
    vec![jpeg, png, webp, gif]
}

#[test]
fn a_broken_image_is_refused_or_kept_without_what_it_told() {
    let photos = photos();
    let has_secret = |bytes: &[u8]| bytes.windows(SECRET.len()).any(|part| part == SECRET);
    for photo in &photos {
        let upload = Upload::new("a.png", photo.clone()).unwrap();
        assert!(
            upload.kind.starts_with("image/") && upload.image.is_some(),
            "{}",
            upload.kind
        );
        assert!(
            has_secret(photo) && !has_secret(&upload.bytes),
            "{}",
            upload.kind
        );
    }

    let mut random = Random(0x1ea6);
    let mut images = 0;
    for _ in 0..rounds(3000) {
        let mut bytes = random.of(&photos).clone();
        for _ in 0..=random.below(4) {
            let at = random.below(bytes.len());
            match random.below(5) {
                0 => bytes[at] = random.next() as u8,
                1 => bytes[at] = *random.of(&[0, 1, 0x7f, 0x80, 0xff]),
                2 => bytes.truncate(at.max(1)),
                3 => {
                    let end = (at + random.below(40)).min(bytes.len());
                    let part = bytes[at..end].to_vec();
                    bytes.splice(at..at, part);
                }
                _ => _ = bytes.remove(at.min(bytes.len() - 1)),
            }
            if bytes.is_empty() {
                bytes.push(0);
            }
        }
        let start = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| Upload::new("a.png", bytes.clone())));
        let shown = || URL_SAFE_NO_PAD.encode(&bytes);
        let result = result.unwrap_or_else(|_| panic!("it panics on {}", shown()));
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "too long on {}",
            shown()
        );
        let Ok(upload) = result else { continue };
        if let Some(picture) = upload.image {
            images += 1;
            assert!(picture.width > 0 && picture.height > 0);
            // What is kept as an image is one, and is as it would be made of itself.
            let again = Upload::new("a.png", upload.bytes.clone())
                .unwrap_or_else(|e| panic!("{e:?}: {}", shown()));
            assert_eq!(again.kind, upload.kind, "{}", shown());
            assert_eq!(again.bytes, upload.bytes, "{}", shown());
        } else {
            assert!(
                !upload.kind.starts_with("image/"),
                "shown as an image: {}",
                shown()
            );
        }
    }
    assert!(images > 100, "nothing survives being changed: {images}");
}

// ---- Cursors and searches ----

fn encoded(value: &Value) -> String {
    URL_SAFE_NO_PAD.encode(value.to_string())
}

fn hostile_value(random: &mut Random, depth: usize) -> Value {
    match random.below(if depth > 2 { 8 } else { 10 }) {
        0 => Value::Null,
        1 => json!(true),
        2 => json!(-1),
        3 => json!(i64::MAX),
        4 => json!(u64::MAX),
        5 => json!(1e300),
        6 => json!("' OR 1=1 --"),
        7 => json!(*random.of(&["", "\0", "a", "é", "0197", "2026-12-22T00:00:00Z"])),
        8 => (0..random.below(5))
            .map(|_| hostile_value(random, depth + 1))
            .collect(),
        _ => json!({ "a": hostile_value(random, depth + 1) }),
    }
}

#[tokio::test]
async fn a_cursor_that_was_made_up_is_refused_or_harmless() {
    let w = World::new();
    let agent = w.agent("casa", "codex", Role::Admin).token;
    let casa = "/workspaces/casa";
    let post = async |path: &str, body: Value| {
        let (status, answer) = w
            .api(&agent, "POST", &format!("{casa}{path}"), Some(body))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{path}: {answer}");
    };
    for n in 0..3 {
        post("/cards", json!({ "title": format!("Word {n}") })).await;
        post(
            "/pages",
            json!({ "title": format!("Word {n}"), "body": "word" }),
        )
        .await;
        post("/boards", json!({ "name": format!("Board {n}") })).await;
    }
    let (_, cards) = w
        .api(&agent, "GET", &format!("{casa}/cards?view=full"), None)
        .await;
    let key = cards["items"][0]["key"].as_str().unwrap();
    for n in 0..3 {
        post(
            &format!("/cards/{key}/comments"),
            json!({ "body": format!("word {n}") }),
        )
        .await;
    }
    let lists = [
        "/workspaces?".to_owned(),
        format!("{casa}/members?"),
        format!("{casa}/agents?"),
        format!("{casa}/agents/codex/tokens?"),
        format!("{casa}/events?"),
        format!("{casa}/search?q=word&"),
        format!("{casa}/boards?"),
        format!("{casa}/cards?"),
        format!("{casa}/cards?q=word&"),
        format!("{casa}/cards/{key}/comments?"),
        format!("{casa}/cards/{key}/attachments?"),
        format!("{casa}/attachments?"),
        format!("{casa}/pages?"),
        format!("{casa}/pages/word-0/versions?"),
        format!("{casa}/pages/word-0/backlinks?"),
    ];

    let mut random = Random(0xc0de);
    for list in &lists {
        // The shape that its own cursors have, with other things in it, gets further than noise.
        let (status, first) = w.api(&agent, "GET", &format!("{list}limit=1"), None).await;
        assert_eq!(status, StatusCode::OK, "{list}: {first}");
        let own = first["next_cursor"].as_str();
        let own: Option<Value> =
            own.map(|own| serde_json::from_slice(&URL_SAFE_NO_PAD.decode(own).unwrap()).unwrap());
        for _ in 0..rounds(25) {
            let cursor = match (&own, random.below(4)) {
                (_, 0) => random.text(
                    &["a", "%00", "%F0%9F%9A%80", "-", "_", "=", "AAAA", "%27"],
                    6,
                ),
                (Some(Value::Array(parts)), 1 | 2) => {
                    let mut parts = parts.clone();
                    let at = random.below(parts.len());
                    parts[at] = hostile_value(&mut random, 0);
                    encoded(&parts.into())
                }
                _ => encoded(&hostile_value(&mut random, 0)),
            };
            let (status, answer) = w
                .api(
                    &agent,
                    "GET",
                    &format!("{list}limit=1&cursor={cursor}"),
                    None,
                )
                .await;
            assert!(
                matches!(status, StatusCode::OK | StatusCode::BAD_REQUEST),
                "{list}cursor={cursor}: {status} {answer}"
            );
        }
    }
}

#[tokio::test]
async fn a_search_takes_whatever_is_typed_and_finds_the_words_in_it() {
    let w = World::new();
    let agent = w.agent("casa", "codex", Role::Member).token;
    let card = json!({"title": "Migração do esquema", "description": "before the deploy"});
    w.api(&agent, "POST", "/workspaces/casa/cards", Some(card))
        .await;
    // What FTS5 gives a meaning to, and what a URL does.
    const PIECES: &[&str] = &[
        "\"", "'", "*", "(", ")", ":", "^", "-", "+", "{", "}", ",", ".", ";", "\\", "/", "%",
        "\0", "\n", " ", " ", " AND ", " OR ", " NOT ", " NEAR(", "title:", "rank", "é", "🚀",
        "\u{301}", "\u{202e}",
    ];
    // Only marks, so that the words are the only ones: every word has to match.
    const MARKS: &[&str] = &[
        "\"", "'", "*", "(", ")", ":", "^", "+", "{", "}", ",", ";", " ", "\n",
    ];
    let mut random = Random(0xfeed);
    let ask = async |path: &str, q: &str| {
        let query = serde_urlencoded::to_string([("q", q)]).unwrap();
        w.api(
            &agent,
            "GET",
            &format!("/workspaces/casa/{path}?{query}"),
            None,
        )
        .await
    };
    for _ in 0..rounds(300) {
        let noise = random.text(PIECES, 12);
        for path in ["search", "cards"] {
            let (status, answer) = ask(path, &noise).await;
            assert_eq!(status, StatusCode::OK, "{path} {noise:?}: {answer}");
        }
        let marks = [
            random.text(MARKS, 4),
            random.text(MARKS, 4),
            random.text(MARKS, 4),
        ];
        let q = format!("{} migracao {} ESQUEMA {}", marks[0], marks[1], marks[2]);
        let (status, answer) = ask("search", &q).await;
        assert_eq!(status, StatusCode::OK, "{q:?}: {answer}");
        assert_eq!(
            answer["items"].as_array().unwrap().len(),
            1,
            "{q:?} finds nothing"
        );
    }
}

/// The output of a command, colours and all, is what agents and people paste most.
#[tokio::test]
async fn a_terminal_s_output_is_kept_without_its_codes_everywhere() {
    const PASTED: &str = "\u{1b}[1;31merror\u{1b}[0m: \u{1b}]8;;https://a.example\u{7}see\u{1b}]8;;\u{7}\r\nrow\u{8}";
    let w = World::new();
    let agent = w.agent("casa", "codex", Role::Member).token;
    let send = async |method: &str, path: &str, body: Value| {
        let path = format!("/workspaces/casa{path}");
        w.api(&agent, method, &path, Some(body)).await
    };
    let (status, card) = send(
        "POST",
        "/cards",
        json!({"title": "It fails", "description": PASTED}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{card}");
    assert_eq!(card["description"], "error: see\r\nrow");
    let comments = format!("/cards/{}/comments", card["key"].as_str().unwrap());
    let (_, comment) = send("POST", &comments, json!({ "body": PASTED })).await;
    assert_eq!(comment["body"], "error: see\r\nrow");
    // What is left of nothing but codes is nothing.
    let (status, _) = send("POST", &comments, json!({"body": "\u{1b}[0m\u{7}"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (_, page) = send("POST", "/pages", json!({"title": "Runs", "body": PASTED})).await;
    let path = format!("/pages/{}", page["slug"].as_str().unwrap());
    // Words copied from the terminal, too, are found in what was kept.
    let replace = json!({"old": "\u{1b}[1merror\u{1b}[0m", "new": "\u{1b}[32mok\u{1b}[0m"});
    let (status, changed) = send(
        "PATCH",
        &path,
        json!({"base_version": 1, "replace": replace}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let (_, page) = w
        .api(&agent, "GET", &format!("/workspaces/casa{path}"), None)
        .await;
    assert_eq!(page["body"], "ok: see\nrow");
}
