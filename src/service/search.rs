//! One full-text index for every kind of content.

use serde::{Serialize, Serializer};

use super::access::{Access, Actor, Role};
use super::attachments;
use super::query_all;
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
        // An id is no word: it would only be noise in the excerpts, and match by accident.
        let body = attachments::without_ids(entry.body);
        self.execute(
            "INSERT INTO search_entries (workspace_id, kind, subject_id, title, body, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (workspace_id, kind, subject_id) DO UPDATE
             SET title = excluded.title, body = excluded.body, updated_at = excluded.updated_at",
            (
                &access.workspace.id,
                entry.kind,
                entry.subject_id,
                entry.title,
                body,
                Timestamp::now(),
            ),
        )?;
        Ok(())
    }

    pub fn unindex(&self, access: &Access, kind: &str, subject_id: &str) -> Result<()> {
        self.execute(
            "DELETE FROM search_entries WHERE workspace_id = ?1 AND kind = ?2 AND subject_id = ?3",
            (&access.workspace.id, kind, subject_id),
        )?;
        Ok(())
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
#[derive(Debug, Clone)]
pub struct Snippet(String);

// Private-use characters around each match: unlike markup, they survive escaping and cannot be
// mistaken for content.
const OPEN: char = '\u{E000}';
const CLOSE: char = '\u{E001}';

impl Snippet {
    /// `text` with each match written `[like this]`, for sample data.
    pub fn sample(text: &str) -> Self {
        Self(text.replace('[', "\u{E000}").replace(']', "\u{E001}"))
    }

    /// The pieces of the excerpt, and whether each is a match.
    pub fn parts(&self) -> impl Iterator<Item = (bool, &str)> {
        self.0
            .split_inclusive([OPEN, CLOSE])
            .map(|part| (part.ends_with(CLOSE), part.trim_end_matches([OPEN, CLOSE])))
            .filter(|(_, text)| !text.is_empty())
    }
}

impl Serialize for Snippet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.replace([OPEN, CLOSE], ""))
    }
}

/// Turns what somebody typed into an FTS5 query: every word must match, the last one as a prefix.
/// Words are quoted, so FTS5's own syntax is never interpreted.
pub(super) fn to_fts(query: &str) -> Option<String> {
    let words: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(16)
        .map(|word| format!("\"{word}\""))
        .collect();
    (!words.is_empty()).then(|| words.join(" ") + "*")
}

const SEARCH: &str = "WITH matches (id, rank) AS MATERIALIZED (
         SELECT rowid, bm25(search_fts, 8.0, 1.0) FROM search_fts WHERE search_fts MATCH ?1
     ), found AS (
         SELECT m.id, m.rank, s.updated_at, iif(cc.id IS NULL, s.kind, 'card') AS kind,
                coalesce(cc.card_id, s.subject_id) AS subject_id
         FROM matches m JOIN search_entries s ON s.id = m.id
         LEFT JOIN card_comments cc ON s.kind = 'comment' AND cc.id = s.subject_id
         WHERE s.workspace_id = ?2
     ), best AS (
         SELECT *, row_number() OVER (PARTITION BY kind, subject_id ORDER BY rank, id) AS n
         FROM found WHERE ?3 IS NULL OR kind = ?3
     ), page AS MATERIALIZED (
         -- An excerpt takes long to make: only for what is shown.
         SELECT kind, subject_id, id, rank, updated_at FROM best
         WHERE n = 1 ORDER BY rank, id LIMIT ?4 OFFSET ?5
     )
     SELECT p.kind, p.subject_id, s.title,
            (SELECT snippet(search_fts, 1, char(0xE000), char(0xE001), '…', 24)
             FROM search_fts WHERE search_fts MATCH ?1 AND rowid = p.id),
            max(p.updated_at, s.updated_at),
            (SELECT slug FROM pages WHERE p.kind = 'page' AND id = p.subject_id)
     FROM page p JOIN search_entries s
       ON s.workspace_id = ?2 AND s.kind = p.kind AND s.subject_id = p.subject_id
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
        let rows = match to_fts(query) {
            None => Vec::new(),
            Some(fts) => query_all(
                connection,
                SEARCH,
                (fts, &access.workspace.id, kind, page.fetch(), offset),
                |row| {
                    Ok(Hit {
                        kind: row.get(0)?,
                        id: row.get(1)?,
                        title: row.get(2)?,
                        snippet: Snippet(row.get(3)?),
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
    use crate::service::plan;

    #[test]
    fn excerpts_are_made_only_for_what_is_shown() {
        let plan = plan(SEARCH, ("\"a\"*", "w", None::<&str>, 11, 0));
        let page = plan.find("MATERIALIZE page").expect(&plan);
        let excerpt = plan.find("CORRELATED SCALAR SUBQUERY").expect(&plan);
        assert!(page < excerpt, "{plan}");
    }

    #[test]
    fn fts_syntax_is_never_interpreted() {
        assert_eq!(
            to_fts("foo\" OR (bar*").as_deref(),
            Some(r#""foo" "OR" "bar"*"#)
        );
        assert_eq!(to_fts("  -- \"\" "), None);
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
