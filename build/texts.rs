//! Turns texts/*.toml into Rust: the languages, a constant for each text, and what it says in each language.
//!
//! English and Portuguese have every text, or nothing builds. A text that another language lacks, or whose
//! placeholders, tags or commands are not those of the English, is said in English: that never stops a build, and
//! scripts/texts.py is what tells the translator.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;

/// `[section]`s and their `key = "text"` lines, in order. The part of TOML that the files keep to.
type Table = Vec<(String, BTreeMap<String, String>)>;
/// A text's forms, by the name of the plural: `other` alone if it has none.
type Forms = BTreeMap<String, String>;

/// The product's name, in the place of `{product}`, and `ui::PRODUCT`.
const PRODUCT: &str = "feedme";
const WRITTEN: [&str; 2] = ["en", "pt-BR"];
/// Languages made from the English, to see what was forgotten. Only debug builds have them.
const PSEUDO: [&str; 2] = ["en-XA", "ar-XB"];

fn parse(path: &str) -> Table {
    println!("cargo:rerun-if-changed={path}");
    let source = fs::read_to_string(path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let mut table = Table::new();
    for (at, line) in source.lines().enumerate() {
        let line = line.trim();
        let wrong = |what: &str| -> ! { panic!("{path}:{}: {what}: {line}", at + 1) };
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[') {
            let Some(name) = name.strip_suffix(']') else {
                wrong("a header is [section.name], alone on its line")
            };
            if table.iter().any(|(known, _)| known == name) {
                wrong("this is here twice");
            }
            table.push((name.to_owned(), BTreeMap::new()));
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            wrong("a line is key = \"text\"")
        };
        let Some(value) = unquote(value.trim()) else {
            wrong(
                "a text is in double quotes on one line, with \\\" \\\\ \\n and \\u1234 as in TOML",
            )
        };
        let Some((_, entry)) = table.last_mut() else {
            wrong("this is under no header")
        };
        if entry.insert(key.trim().to_owned(), value).is_some() {
            wrong("this is here twice");
        }
    }
    table
}

fn unquote(quoted: &str) -> Option<String> {
    let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
    let mut text = String::new();
    let mut letters = inner.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => return None,
            '\\' => match letters.next()? {
                'n' => text.push('\n'),
                'u' => {
                    let digits: String = letters.by_ref().take(4).collect();
                    text.push(char::from_u32(u32::from_str_radix(&digits, 16).ok()?)?);
                }
                same @ ('"' | '\\') => text.push(same),
                _ => return None,
            },
            letter => text.push(letter),
        }
    }
    Some(text)
}

/// What `entry` says in `code`: `es = "…"`, or `es.one = "…"` and its other forms. Empty if nothing.
fn forms(entry: &BTreeMap<String, String>, code: &str) -> Forms {
    entry
        .iter()
        .filter(|(_, text)| !text.is_empty())
        .filter_map(|(key, text)| {
            let form = match key.strip_prefix(code)? {
                "" => "other",
                form => form.strip_prefix('.')?,
            };
            Some((form.to_owned(), text.clone()))
        })
        .collect()
}

/// What a translation cannot change: the names of its placeholders, its tags, and all that is to be typed or run.
/// scripts/texts.py has the same rules, and says which one was broken.
#[derive(PartialEq, Eq, Debug)]
struct Shape {
    names: BTreeSet<String>,
    tags: Vec<String>,
    typed: Vec<String>,
}

fn shape(text: &str) -> Option<Shape> {
    let (mut names, mut tags, mut typed) = (BTreeSet::new(), Vec::new(), Vec::new());
    let mut rest = text;
    let mut open: Option<&str> = None;
    while let Some(at) = rest.find(['{', '}', '<', '>']) {
        let close = match rest.as_bytes()[at] {
            b'{' => '}',
            b'<' => '>',
            _ => return None,
        };
        let inside = &rest[at + 1..];
        let end = inside.find(close)?;
        let name = &inside[..end];
        let word = name
            .strip_prefix('/')
            .filter(|_| close == '>')
            .unwrap_or(name);
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
        if word.is_empty() || !word.chars().all(plain) {
            return None;
        }
        if close == '}' {
            names.insert(name.to_owned());
        } else if name.starts_with('/') {
            // One is closed before the next opens.
            if open.take() != Some(word) {
                return None;
            }
            if word == "code" {
                typed.push(rest[..at].to_owned());
            }
        } else if open.replace(word).is_some() {
            return None;
        } else {
            tags.push(word.to_owned());
        }
        rest = &inside[end + 1..];
    }
    if open.is_some() {
        return None;
    }
    let ticked = text.split('`');
    typed.extend(ticked.skip(1).step_by(2).map(str::to_owned));
    for sign in ["`", "$", "|", "://"] {
        typed.push(format!("{}{sign}", text.matches(sign).count()));
    }
    tags.sort();
    typed.sort();
    Some(Shape { names, tags, typed })
}

/// The number is left out only where a form is for one number alone.
fn without_count(shape: &Shape) -> Shape {
    let mut names = shape.names.clone();
    names.remove("count");
    Shape {
        names,
        tags: shape.tags.clone(),
        typed: shape.typed.clone(),
    }
}

fn fits(english: &Forms, forms: &Forms, plurals: &[String]) -> bool {
    let Some(wanted) = shape(&english["other"]) else {
        return false;
    };
    let plural = wanted.names.contains("count");
    let complete = if plural {
        forms.keys().eq(plurals.iter().collect::<BTreeSet<_>>())
    } else {
        forms.keys().eq(["other"])
    };
    complete
        && forms.values().all(|text| {
            shape(text).is_some_and(|found| {
                if plural {
                    without_count(&found) == without_count(&wanted)
                } else {
                    found == wanted
                }
            })
        })
}

/// Letters with accents, each vowel twice: long, readable, and nothing like a text that was written in the code.
/// In `ar-XB` each word is written from right to left instead.
fn pseudo(text: &str, code: &str) -> String {
    let mut out = String::from("⟦");
    let mut rest = text;
    while !rest.is_empty() {
        let (words, inside) = match rest.find(['{', '<', '`']) {
            Some(at) => {
                let close = match rest.as_bytes()[at] {
                    b'{' => "}",
                    _ if rest[at..].starts_with("<code>") => "</code>",
                    b'<' => ">",
                    _ => "`",
                };
                let end = at + 1 + rest[at + 1..].find(close).unwrap() + close.len();
                (&rest[..at], &rest[at..end])
            }
            None => (rest, ""),
        };
        rest = &rest[words.len() + inside.len()..];
        if code == "ar-XB" {
            for word in words.split_inclusive(char::is_whitespace) {
                let bare = word.trim_end();
                let space = &word[bare.len()..];
                if bare.is_empty() {
                    out += space;
                } else {
                    write!(out, "\u{202e}{bare}\u{202c}{space}").unwrap();
                }
            }
        } else {
            for letter in words.chars() {
                let accented = match letter {
                    'a' => "áà",
                    'e' => "éè",
                    'i' => "íì",
                    'o' => "óò",
                    'u' => "úù",
                    'A' => "Å",
                    'E' => "É",
                    'I' => "Î",
                    'O' => "Ö",
                    'U' => "Û",
                    'c' => "ç",
                    'n' => "ñ",
                    's' => "š",
                    'y' => "ý",
                    'r' => "ŕ",
                    'l' => "ļ",
                    't' => "ţ",
                    _ => {
                        out.push(letter);
                        continue;
                    }
                };
                out += accented;
            }
        }
        out += inside;
    }
    out + "⟧"
}

pub fn generate() -> String {
    println!("cargo:rerun-if-changed=texts");
    println!("cargo:rerun-if-changed=build");
    let languages = parse("texts/languages.toml");
    let required = fs::read_to_string("texts/required.txt").unwrap();
    let required: Vec<&str> = required
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();

    let mut english: Vec<(String, Forms)> = Vec::new();
    for (key, entry) in parse("texts/en.toml") {
        // A section's own note.
        if !key.contains('.') {
            continue;
        }
        let forms = forms(&entry, "en");
        let parts: Vec<&str> = key.split('.').collect();
        assert!(
            parts.len() == 2,
            "texts/en.toml: [{key}] is not [section.name]"
        );
        let shape = forms.get("other").and_then(|text| shape(text));
        let shape =
            shape.unwrap_or_else(|| panic!("texts/en.toml: {key} has no English that can be read"));
        let plurals: &[&str] = match shape.names.contains("count") {
            true => &["one", "other"],
            false => &["other"],
        };
        assert!(
            forms.keys().eq(plurals),
            "texts/en.toml: {key} has {{count}}, and needs en.one and en.other, or has no {{count}} and needs en alone"
        );
        let plurals: Vec<String> = plurals.iter().map(|&form| form.to_owned()).collect();
        assert!(
            fits(&forms, &forms, &plurals),
            "texts/en.toml: the forms of {key} differ"
        );
        english.push((key, forms));
    }
    for key in &required {
        assert!(
            english.iter().any(|(known, _)| known == key),
            "texts/required.txt: {key} is not in texts/en.toml"
        );
    }

    let mut code = String::new();
    let mut list = String::new();
    let mut variants = String::new();
    let mut offered = String::new();
    let mut said = String::new();
    let english_words = &languages[0].1;
    let pseudo_words = |code: &str| {
        let mut words = english_words.clone();
        let (variant, name, direction) = match code {
            "ar-XB" => ("PseudoRightToLeft", "Right to left (test)", "rtl"),
            _ => ("PseudoAccented", "Accented (test)", "ltr"),
        };
        words.insert("variant".into(), variant.into());
        words.insert("name".into(), name.into());
        words.insert("direction".into(), direction.into());
        words
    };
    let all = languages
        .iter()
        .cloned()
        .chain(PSEUDO.map(|code| (code.to_owned(), pseudo_words(code))));
    for (tag, words) in all {
        let is_pseudo = PSEUDO.contains(&tag.as_str());
        let only = if is_pseudo {
            "#[cfg(debug_assertions)] "
        } else {
            ""
        };
        let variant = &words["variant"];
        let plurals: Vec<String> = words["plurals"].split(' ').map(str::to_owned).collect();
        writeln!(variants, "    /// {}\n    {only}{variant},", words["name"]).unwrap();
        writeln!(
            list,
            "    {only}Info {{ language: Language::{variant}, code: {tag:?}, name: {:?}, right_to_left: {}, plurals: &{plurals:?}, \
             date: {:?}, moment: {:?}, group: {:?}, decimal: {:?} }},",
            words["name"],
            words["direction"] == "rtl",
            words["date"],
            format!("{}{}%H:%M UTC", words["date"], words["join"]),
            words["group"],
            words["decimal"],
        )
        .unwrap();

        let path = format!("texts/{tag}.toml");
        // Those translated from an English that has changed since. They still count as translated: a new wording of ours
        // shows in English where the old translation no longer fits, and takes no language away.
        let mut old = BTreeSet::new();
        let own: BTreeMap<String, Forms> = if fs::exists(&path).unwrap() {
            parse(&path)
                .into_iter()
                .filter(|(key, _)| key != "language")
                .map(|(key, entry)| {
                    let text = forms(&entry, &tag);
                    let now = english.iter().find(|(known, _)| *known == key);
                    let changed = now.is_some_and(|(_, now)| forms(&entry, "en") != *now);
                    if !text.is_empty() && (changed || entry.contains_key("was")) {
                        old.insert(key.clone());
                    }
                    (key, text)
                })
                .collect()
        } else {
            BTreeMap::new()
        };
        writeln!(said, "    {only}&[").unwrap();
        let mut has = BTreeSet::new();
        for (key, forms) in &english {
            let made: Forms;
            let found = if tag == "en" {
                Some(forms)
            } else if is_pseudo {
                made = forms
                    .iter()
                    .map(|(form, text)| (form.clone(), pseudo(text, &tag)))
                    .collect();
                Some(&made)
            } else {
                own.get(key).filter(|own| fits(forms, own, &plurals))
            };
            assert!(
                found.is_some() || !WRITTEN.contains(&tag.as_str()),
                "{path}: {key} is missing, or its placeholders, tags or plurals differ: python3 scripts/texts.py check {tag}"
            );
            if found.is_some() || old.contains(key) {
                has.insert(key.as_str());
            }
            let Some(found) = found else {
                writeln!(said, "        &[],").unwrap();
                continue;
            };
            // In the order of the language's list, which is what `Language::form` answers with.
            let texts: Vec<&String> = match found.len() {
                1 => found.values().collect(),
                _ => plurals.iter().map(|form| &found[form]).collect(),
            };
            let texts: Vec<String> = texts
                .iter()
                .map(|text| text.replace("{product}", PRODUCT))
                .collect();
            writeln!(said, "        &{texts:?},").unwrap();
        }
        writeln!(said, "    ],").unwrap();
        if is_pseudo || (tag != "en" && own.is_empty()) {
            continue;
        }
        if required.iter().all(|key| has.contains(key)) {
            write!(offered, "Language::{variant}, ").unwrap();
        }
    }

    writeln!(
        code,
        "/// A language that people can read the web UI in. The list is texts/languages.toml.\n\
         #[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum Language {{\n{variants}}}\n\
         static INFO: &[Info] = &[\n{list}];\n\
         /// Those with every text of texts/required.txt.\n\
         static OFFERED: &[Language] = &[{offered}];\n\
         /// By language, then by text, then by form. Without any where the English is said instead.\n\
         static SAID: &[&[&[&str]]] = &[\n{said}];\n\
         pub const PRODUCT: &str = {PRODUCT:?};"
    )
    .unwrap();

    let mut sections: BTreeMap<&str, String> = BTreeMap::new();
    for (at, (key, forms)) in english.iter().enumerate() {
        let (section, name) = key.split_once('.').unwrap();
        let shape = shape(&forms["other"]).unwrap();
        // The product's is filled in already.
        let names: Vec<&String> = shape
            .names
            .iter()
            .filter(|name| *name != "product")
            .collect();
        // Their attributes come from where the text is used.
        let own = ["code", "em", "strong"];
        let tags: Vec<&String> = shape
            .tags
            .iter()
            .filter(|tag| !own.contains(&tag.as_str()))
            .collect();
        writeln!(
            sections.entry(section).or_default(),
            "    /// {:?}\n    pub const {name}: Text = Text {{ at: {at}, names: &{names:?}, tags: &{tags:?}, \
             plain: {} }};",
            forms["other"],
            shape.tags.is_empty(),
        )
        .unwrap();
    }
    let tags: Vec<String> = sections
        .into_iter()
        .map(|(section, texts)| {
            format!("#[allow(non_upper_case_globals)]\npub mod {section} {{\n    use super::Text;\n{texts}}}\n")
        })
        .collect();
    code + &tags.concat()
}
