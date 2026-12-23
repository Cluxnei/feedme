//! Text for reading by default, the API's own JSON with `--json`. Results go to stdout; notes and
//! errors to stderr, which with `--json` is JSON too, one object per line.

use std::io::{ErrorKind, IsTerminal, Write};

use serde_json::{Value, json};

use super::failure::Failure;

#[derive(Clone, Copy)]
pub struct Output {
    pub json: bool,
    terminal: bool,
    color: bool,
}

impl Output {
    pub fn new(json: bool) -> Self {
        let terminal = std::io::stdout().is_terminal();
        let plain = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
        Self {
            json,
            terminal,
            color: terminal && !plain,
        }
    }

    /// A result: `value` as it is, or as `text` has it.
    pub fn show(&self, value: &Value, text: impl FnOnce(&Value) -> String) {
        if self.json {
            self.write(&format!("{value}\n"));
            return;
        }
        let mut text = text(value);
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        self.write(&text);
    }

    pub fn write(&self, text: &str) {
        let mut out = std::io::stdout().lock();
        // What others wrote must not drive the terminal. A pipe gets every byte as it is.
        let clean;
        let text = if self.terminal && !self.json {
            clean = self.paint(&printable(text));
            &clean
        } else {
            text
        };
        let written = out.write_all(text.as_bytes()).and_then(|()| out.flush());
        if let Err(error) = written {
            // Whoever was reading, `head` for one, has what it wanted.
            if error.kind() == ErrorKind::BrokenPipe {
                std::process::exit(0);
            }
            eprintln!("error: cannot write the answer: {error}");
            std::process::exit(1);
        }
    }

    /// The first word of a line that is a card's key, in bold.
    fn paint(&self, text: &str) -> String {
        if !self.color {
            return text.to_owned();
        }
        let line = |line: &str| match line.split_once(' ') {
            Some((key, rest)) if is_key(key) => format!("\x1b[1m{key}\x1b[0m {rest}"),
            _ => line.to_owned(),
        };
        text.split_inclusive('\n').map(line).collect()
    }

    /// Something to know that is not the answer.
    pub fn note(&self, note: &str) {
        if self.json {
            eprintln!("{}", json!({ "note": note }));
        } else {
            eprintln!("{}", printable(note));
        }
    }

    pub fn failure(&self, failure: &Failure) {
        if let Some(error) = &failure.error {
            if self.json {
                eprintln!("{}", json!({ "error": error }));
            } else {
                eprintln!("error: {}", printable(failure.message()));
                if let Some(next) = failure.next() {
                    eprintln!("next: {next}");
                }
            }
        }
    }
}

fn is_key(word: &str) -> bool {
    word.split_once('-').is_some_and(|(prefix, number)| {
        !prefix.is_empty()
            && prefix
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
    })
}

fn printable(text: &str) -> String {
    let harmless = |c: &char| !c.is_control() || matches!(c, '\n' | '\t');
    text.chars().filter(harmless).collect()
}

/// The string at a JSON pointer, empty if there is none.
pub fn text<'v>(value: &'v Value, pointer: &str) -> &'v str {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or("")
}

/// `2026-12-22T14:03:00Z`, without the fraction.
pub fn when(value: &Value, pointer: &str) -> String {
    let time = text(value, pointer);
    match time.split_once('.') {
        Some((seconds, _)) => format!("{seconds}Z"),
        None => time.to_owned(),
    }
}

/// The strings of an array.
pub fn words(value: &Value) -> Vec<&str> {
    let items = value.as_array().map(Vec::as_slice).unwrap_or_default();
    items.iter().filter_map(Value::as_str).collect()
}

/// One line for each item of a list, or `empty`.
pub fn lines(list: &Value, empty: &str, line: impl Fn(&Value) -> String) -> String {
    match list["items"].as_array() {
        Some(items) if !items.is_empty() => items.iter().map(|item| line(item) + "\n").collect(),
        _ => format!("{empty}\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_others_cannot_drive_the_terminal() {
        assert_eq!(printable("a\x1b[2Jb\tc\r\n\u{9b}d"), "a[2Jb\tc\nd");
    }

    #[test]
    fn only_keys_are_painted() {
        for (word, key) in [
            ("FM-12", true),
            ("FM-", false),
            ("a-1", false),
            ("title:", false),
        ] {
            assert_eq!(is_key(word), key, "{word}");
        }
    }
}
