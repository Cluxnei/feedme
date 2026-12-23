//! Cursor pagination, the same for every list: `?limit=&cursor=` in, `{items, next_cursor}` out.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{Error, Result};

const DEFAULT_LIMIT: usize = 50;
pub const MAX_LIMIT: usize = 100;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PageRequest {
    pub limit: Option<usize>,
    pub cursor: Option<String>,
}

impl PageRequest {
    pub fn limit(&self) -> usize {
        self.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
    }

    /// The SQL `LIMIT`: one row more than asked for, which is how `Page::build` sees a next page.
    pub fn fetch(&self) -> i64 {
        self.limit() as i64 + 1
    }

    /// The key of the last item of the previous page.
    pub fn after<K: DeserializeOwned>(&self) -> Result<Option<K>> {
        let Some(cursor) = self.cursor.as_deref().filter(|cursor| !cursor.is_empty()) else {
            return Ok(None);
        };
        URL_SAFE_NO_PAD
            .decode(cursor)
            .ok()
            .and_then(|json| serde_json::from_slice(&json).ok())
            .map(Some)
            .ok_or_else(|| Error::BadRequest("invalid cursor".into()))
    }
}

/// Of the page that begins after the item with this key.
pub fn cursor(key: &impl Serialize) -> String {
    let json = serde_json::to_vec(key).expect("a cursor key serializes");
    URL_SAFE_NO_PAD.encode(json)
}

#[derive(Debug, Serialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Pass it back as `cursor` for the next page. Null on the last one.
    pub next_cursor: Option<String>,
}

impl<T> Page<T> {
    /// `rows` were fetched with `LIMIT request.fetch()`; `key` is what the query orders by.
    pub fn build<K: Serialize>(
        mut rows: Vec<T>,
        request: &PageRequest,
        key: impl Fn(&T) -> K,
    ) -> Self {
        let more = rows.len() > request.limit();
        rows.truncate(request.limit());
        let next_cursor = rows.last().filter(|_| more).map(|last| cursor(&key(last)));
        Self {
            items: rows,
            next_cursor,
        }
    }
}
