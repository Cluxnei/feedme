//! The languages of the web UI, and of what a new board starts with.

use std::str::FromStr;

use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
pub enum Language {
    #[serde(rename = "en")]
    #[value(name = "en")]
    English,
    #[serde(rename = "pt-BR")]
    #[value(name = "pt-BR")]
    Portuguese,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::English, Self::Portuguese];

    /// The language's tag: in `<html lang>`, the cookie, the database and the API.
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Portuguese => "pt-BR",
        }
    }

    /// Its name, in itself.
    pub fn name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Portuguese => "Português",
        }
    }

    /// A text of the UI. Both are written where it is used, so that neither can be missing.
    pub fn pick<T>(self, english: T, portuguese: T) -> T {
        match self {
            Self::English => english,
            Self::Portuguese => portuguese,
        }
    }

    /// The one that an `Accept-Language` header likes best, if it names any of them. Every
    /// Portuguese counts: it is closer than English to who asks for it.
    pub fn accepted(header: &str) -> Option<Self> {
        let mut best = None;
        for range in header.split(',') {
            let mut parts = range.split(';').map(str::trim);
            let tag = parts.next().unwrap_or_default();
            let quality = match parts.find_map(|part| part.strip_prefix("q=")) {
                Some(value) => value.parse::<f32>().unwrap_or(0.0),
                None => 1.0,
            };
            let primary = tag.split('-').next().unwrap_or_default();
            let known = Self::ALL.into_iter().find(|language| {
                let code = language.code().split('-').next().unwrap_or_default();
                code.eq_ignore_ascii_case(primary)
            });
            // Between equals, the first.
            if let Some(language) = known
                && quality > best.map_or(0.0, |(_, quality)| quality)
            {
                best = Some((language, quality));
            }
        }
        best.map(|(language, _)| language)
    }
}

impl FromStr for Language {
    type Err = ();

    fn from_str(code: &str) -> Result<Self, ()> {
        Self::ALL
            .into_iter()
            .find(|language| language.code() == code)
            .ok_or(())
    }
}

impl ToSql for Language {
    fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
        self.code().to_sql(a)
    }
}

impl FromSql for Language {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()?
            .parse()
            .map_err(|()| FromSqlError::InvalidType)
    }
}

#[cfg(test)]
mod tests {
    use super::Language::{self, English, Portuguese};

    #[test]
    fn accepts_the_best_known_language() {
        for (header, expected) in [
            ("pt-BR,pt;q=0.9,en;q=0.8", Some(Portuguese)),
            ("en-GB,pt-BR;q=0.9", Some(English)),
            ("fr-FR, en;q=0.3, PT;q=0.7", Some(Portuguese)),
            ("pt-PT", Some(Portuguese)),
            ("en;q=0.5,pt;q=0.5", Some(English)),
            ("pt;q=0, en;q=0.1", Some(English)),
            ("pt;q=0", None),
            ("pt;q=x", None),
            ("fr, *;q=0.5", None),
            ("ptx, english", None),
            ("", None),
        ] {
            assert_eq!(Language::accepted(header), expected, "{header:?}");
        }
    }
}
