//! Which language somebody reads, and how it is written elsewhere. What it says is in texts.rs.

use std::str::FromStr;
use std::sync::LazyLock;

use clap::ValueEnum;
use clap::builder::PossibleValue;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::texts::Language;

impl Language {
    /// The one that an `Accept-Language` header likes best, of those that people are offered.
    pub fn accepted(header: &str) -> Option<Self> {
        let mut best = None;
        for range in header.split(',') {
            let mut parts = range.split(';').map(str::trim);
            let tag = parts.next().unwrap_or_default();
            let quality = match parts.find_map(|part| part.strip_prefix("q=")) {
                Some(value) => value.parse::<f32>().unwrap_or(0.0),
                None => 1.0,
            };
            // Between equals, the first.
            if quality > best.map_or(0.0, |(_, quality)| quality)
                && let Some(language) = Self::closest(tag)
                && language.is_offered()
            {
                best = Some((language, quality));
            }
        }
        best.map(|(language, _)| language)
    }

    /// For a tag of BCP 47. Every Portuguese is the one there is, and every Spanish: closer than English to who asks
    /// for it. Chinese has two scripts, and a region says which one is read there.
    fn closest(tag: &str) -> Option<Self> {
        if let Some(exact) = Self::known().find(|known| known.code().eq_ignore_ascii_case(tag)) {
            return Some(exact);
        }
        let mut parts = tag.split('-');
        let primary = parts.next()?.to_ascii_lowercase();
        if primary == "zh" {
            let traditional = parts.find_map(|part| match part.to_ascii_lowercase().as_str() {
                "hant" | "tw" | "hk" | "mo" => Some(true),
                "hans" | "cn" | "sg" => Some(false),
                _ => None,
            });
            return Some(match traditional {
                Some(true) => Self::TraditionalChinese,
                _ => Self::SimplifiedChinese,
            });
        }
        // What Java and old browsers call Indonesian.
        let primary = if primary == "in" { "id" } else { &primary };
        Self::known().find(|known| known.code().split('-').next() == Some(primary))
    }

    pub fn is_offered(self) -> bool {
        Self::offered().any(|offered| offered == self)
    }
}

/// In the options of the command line, for the language of a workspace: `default_columns` has them all, but the made-up.
impl ValueEnum for Language {
    fn value_variants<'a>() -> &'a [Self] {
        static REAL: LazyLock<Vec<Language>> = LazyLock::new(|| {
            Language::known()
                .filter(|language| !language.is_made_up())
                .collect()
        });
        &REAL
    }

    fn to_possible_value(&self) -> Option<PossibleValue> {
        Some(PossibleValue::new(self.code()))
    }
}

impl Serialize for Language {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl<'de> Deserialize<'de> for Language {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = String::deserialize(deserializer)?;
        code.parse()
            .map_err(|()| de::Error::custom("not a language of the web UI"))
    }
}

impl FromStr for Language {
    type Err = ();

    fn from_str(code: &str) -> Result<Self, ()> {
        Self::known()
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
    use super::Language::{
        self, English, Indonesian, Portuguese, SimplifiedChinese, Spanish, TraditionalChinese,
        Ukrainian,
    };

    #[test]
    fn accepts_the_best_known_language() {
        for (header, expected) in [
            ("pt-BR,pt;q=0.9,en;q=0.8", Some(Portuguese)),
            ("en-GB,pt-BR;q=0.9", Some(English)),
            ("xx-FR, en;q=0.3, PT;q=0.7", Some(Portuguese)),
            ("pt-PT", Some(Portuguese)),
            ("en;q=0.5,pt;q=0.5", Some(English)),
            ("pt;q=0, en;q=0.1", Some(English)),
            ("pt;q=0", None),
            ("pt;q=x", None),
            ("xx, *;q=0.5", None),
            ("ptx, english", None),
            ("", None),
        ] {
            assert_eq!(Language::accepted(header), expected, "{header:?}");
        }
    }

    #[test]
    fn regions_and_scripts_lead_to_the_closest() {
        for (tag, expected) in [
            ("es-419", Some(Spanish)),
            ("ES-mx", Some(Spanish)),
            ("pt-PT", Some(Portuguese)),
            ("zh", Some(SimplifiedChinese)),
            ("zh-CN", Some(SimplifiedChinese)),
            ("zh-SG", Some(SimplifiedChinese)),
            ("zh-Hans-HK", Some(SimplifiedChinese)),
            ("zh-TW", Some(TraditionalChinese)),
            ("zh-HK", Some(TraditionalChinese)),
            ("zh-hant", Some(TraditionalChinese)),
            ("zh-Hant-CN", Some(TraditionalChinese)),
            ("in-ID", Some(Indonesian)),
            ("uk-UA", Some(Ukrainian)),
            ("yue", None),
            ("", None),
        ] {
            assert_eq!(Language::closest(tag), expected, "{tag:?}");
        }
    }

    #[test]
    fn only_what_is_offered_is_accepted() {
        for language in Language::known() {
            let accepted = Language::accepted(&format!("{};q=0.9,en;q=0.1", language.code()));
            let expected = if language.is_offered() {
                language
            } else {
                English
            };
            assert_eq!(accepted, Some(expected), "{language:?}");
        }
    }
}
