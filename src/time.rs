use rusqlite::types::{Assign, FromSql, FromSqlResult, ToSql, ValueRef};
use serde::{Serialize, Serializer};

use crate::Language;

/// Unix milliseconds: an integer in SQLite, RFC 3339 in JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp(pub i64);

impl Timestamp {
    pub fn now() -> Self {
        Self(jiff::Timestamp::now().as_millisecond())
    }

    pub fn plus_seconds(self, seconds: i64) -> Self {
        Self(self.0 + seconds * 1000)
    }

    fn utc(self) -> jiff::Timestamp {
        jiff::Timestamp::from_millisecond(self.0).unwrap_or_default()
    }

    pub fn rfc3339(self) -> String {
        self.utc().to_string()
    }

    /// `22 Dec 2026, 14:03 UTC`, or `22/12/2026 14:03 UTC`
    pub fn absolute(self, lang: Language) -> String {
        self.utc().strftime(lang.moment()).to_string()
    }

    /// The day, counted from any one: the same for two moments of the same `date`.
    pub fn day(self) -> i64 {
        self.0.div_euclid(24 * 60 * 60 * 1000)
    }

    /// `22 Dec 2026`, or `22/12/2026`
    pub fn date(self, lang: Language) -> String {
        self.utc().strftime(lang.date()).to_string()
    }

    /// From 1.
    pub fn day_of_month(self) -> i64 {
        self.utc().to_zoned(jiff::tz::TimeZone::UTC).day().into()
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.utc())
    }
}

impl ToSql for Timestamp {
    fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
        self.0.to_sql(a)
    }
}

impl FromSql for Timestamp {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value.as_i64().map(Self)
    }
}
