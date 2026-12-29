//! What commands take: long texts, lengths of time, lists.

use std::io::Read;
use std::time::Duration;

use super::failure::{Failure, Result};

/// `--body` or `--body-file`.
#[derive(clap::Args)]
pub struct Body {
    /// The text, in markdown
    #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
    body: Option<String>,
    /// Read the text from a file, or from stdin if it is `-`
    #[arg(long, value_name = "FILE", conflicts_with = "body")]
    body_file: Option<String>,
}

impl Body {
    pub fn read(self) -> Result<Option<String>> {
        either(self.body, self.body_file)
    }

    pub fn required(self) -> Result<String> {
        self.read()?.ok_or_else(|| {
            Failure::usage("no text: give --body TEXT, or --body-file FILE (`-` is stdin)")
        })
    }
}

/// A text given as it is, or by the name of its file.
pub fn either(text: Option<String>, file: Option<String>) -> Result<Option<String>> {
    match (text, file) {
        (Some(text), _) => Ok(Some(text)),
        (None, Some(file)) => read_file(&file).map(Some),
        (None, None) => Ok(None),
    }
}

pub fn read_file(file: &str) -> Result<String> {
    let mut text = String::new();
    let read = if file == "-" {
        std::io::stdin().lock().read_to_string(&mut text)
    } else {
        std::fs::File::open(file).and_then(|mut file| file.read_to_string(&mut text))
    };
    let name = if file == "-" { "stdin" } else { file };
    read.map_err(|error| Failure::usage(format!("cannot read {name}: {error}")))?;
    if text.is_empty() {
        // Most likely what should have written it failed, and that must not blank a page.
        return Err(Failure::usage(format!(
            "{name} is empty: if you mean an empty text, give it inline, as ''"
        )));
    }
    Ok(text)
}

/// `90`, in seconds, or `90s`, `15m`, `2h`.
pub fn duration(text: &str) -> Result<Duration, String> {
    let (number, unit) = match text.strip_suffix(['s', 'm', 'h']) {
        Some(number) => (number, text.as_bytes()[text.len() - 1]),
        None => (text, b's'),
    };
    let seconds = match unit {
        b's' => 1,
        b'm' => 60,
        _ => 3600,
    };
    number
        .parse::<u32>()
        .ok()
        .filter(|number| *number > 0)
        .map(|number| Duration::from_secs(u64::from(number) * seconds))
        .ok_or_else(|| "use seconds, or a number with s, m or h, as in 15m".into())
}

/// How long a claim lasts: a `duration` within the server's bounds, said in the words of the option.
pub fn lease(text: &str) -> Result<Duration, String> {
    match duration(text)? {
        lease if (60..=4 * 3600).contains(&lease.as_secs()) => Ok(lease),
        _ => Err("a claim lasts from 1m to 4h, and `feedme card heartbeat` renews it".into()),
    }
}

/// Without the blanks, so that `--labels ''` is none.
pub fn labels(labels: Vec<String>) -> Vec<String> {
    let labels = labels.into_iter().map(|label| label.trim().to_owned());
    labels.filter(|label| !label.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        for (text, seconds) in [("90", 90), ("90s", 90), ("15m", 900), ("2h", 7200)] {
            assert_eq!(duration(text), Ok(Duration::from_secs(seconds)), "{text}");
        }
        for text in ["", "0", "m", "-5", "1.5h", "1d", "5é"] {
            assert!(duration(text).is_err(), "{text}");
        }
        assert_eq!(lease("4h"), Ok(Duration::from_secs(4 * 3600)));
        for text in ["8h", "8", "1d"] {
            assert!(lease(text).is_err(), "{text}");
        }
    }
}
