//! The history of a page: its versions, what changed between them, and going back.

use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::json;
use similar::TextDiff;

use super::{Current, Draft, PageInfo, author_from_row, check_summary, find, info, record, save};
use crate::page::{Page, PageRequest};
use crate::service::access::{Access, Actor, Role};
use crate::service::events::EventActor;
use crate::service::query_all;
use crate::time::Timestamp;
use crate::{App, Error, Result};

/// A version without its text.
#[derive(Debug, Clone, Serialize)]
pub struct VersionInfo {
    pub version: i64,
    pub title: String,
    pub size: i64,
    pub summary: Option<String>,
    /// The version whose content this one brought back.
    pub restored_from: Option<i64>,
    pub author: EventActor,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, Serialize)]
pub struct Version {
    #[serde(flatten)]
    pub info: VersionInfo,
    pub body: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Restore {
    /// As in `Edit`: the current version, as far as the caller knows.
    pub base_version: i64,
    pub summary: Option<String>,
}

const INFO: &str = "SELECT number, title, size, summary, restored_from,
                           author_kind, author_id, author_name, created_at";

fn from_row(row: &Row) -> rusqlite::Result<VersionInfo> {
    Ok(VersionInfo {
        version: row.get(0)?,
        title: row.get(1)?,
        size: row.get(2)?,
        summary: row.get(3)?,
        restored_from: row.get(4)?,
        author: author_from_row(row, 5)?,
        created_at: row.get(8)?,
    })
}

fn load(connection: &Connection, page: &Current, number: i64) -> Result<Version> {
    connection
        .prepare_cached(&format!(
            "{INFO}, body FROM page_history WHERE page_id = ?1 AND number = ?2"
        ))?
        .query_row((&page.id, number), |row| {
            Ok(Version {
                info: from_row(row)?,
                body: row.get(9)?,
            })
        })
        .optional()?
        .ok_or(Error::NotFound("version"))
}

/// Newest first.
pub fn versions(
    app: &App,
    actor: &Actor,
    slug: &str,
    page: &str,
    request: &PageRequest,
) -> Result<Page<VersionInfo>> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let page = find(connection, &access, page)?;
        let rows = query_all(
            connection,
            &format!(
                "{INFO} FROM page_history
                 WHERE page_id = ?1 AND (?2 IS NULL OR number < ?2) ORDER BY number DESC LIMIT ?3"
            ),
            (&page.id, request.after::<i64>()?, request.fetch()),
            from_row,
        )?;
        Ok(Page::build(rows, request, |version| version.version))
    })
}

pub fn version(app: &App, actor: &Actor, slug: &str, page: &str, number: i64) -> Result<Version> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let page = find(connection, &access, page)?;
        load(connection, &page, number)
    })
}

/// Two versions of a page, to be diffed.
#[derive(Debug)]
pub struct Comparison {
    /// None before the first version: then everything was added.
    pub from: Option<Version>,
    pub to: Version,
    /// The page's current version.
    pub current: i64,
}

impl Comparison {
    pub fn old_body(&self) -> &str {
        self.from.as_ref().map_or("", |version| &version.body)
    }

    /// The changes to the body, in the unified format.
    pub fn unified(&self) -> String {
        TextDiff::configure()
            .timeout(Duration::from_millis(200))
            .diff_lines(self.old_body(), &self.to.body)
            .unified_diff()
            .context_radius(3)
            .to_string()
    }
}

/// `to` is the current version unless given, and `from` the one before `to`. Version 0 is empty.
pub fn compare(
    app: &App,
    actor: &Actor,
    slug: &str,
    page: &str,
    from: Option<i64>,
    to: Option<i64>,
) -> Result<Comparison> {
    app.read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Viewer)?;
        let page = find(connection, &access, page)?;
        let to = load(connection, &page, to.unwrap_or(page.version))?;
        let from = match from.unwrap_or(to.info.version - 1) {
            0 => None,
            number => Some(load(connection, &page, number)?),
        };
        Ok(Comparison {
            from,
            to,
            current: page.version,
        })
    })
}

/// Saves an old version's title and body as a new version. Nothing, if they are the current ones.
pub fn restore(
    app: &App,
    actor: &Actor,
    slug: &str,
    page: &str,
    number: i64,
    how: Restore,
) -> Result<PageInfo> {
    app.write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Member)?;
        let page = find(tx, &access, page)?;
        page.must_be_at(how.base_version)?;
        let old = load(tx, &page, number)?;
        if (&old.info.title, &old.body) != (&page.title, &page.body) {
            let draft = Draft {
                title: old.info.title,
                body: old.body,
                summary: check_summary(how.summary.as_deref())?,
                restored_from: Some(number),
            };
            let version = page.version + 1;
            let names = (&*page.id, &*page.slug);
            save(tx, &access, names, version, &page.body, &draft)?;
            let payload = json!({
                "title": draft.title, "slug": page.slug, "version": version,
                "restored_from": number, "summary": draft.summary,
            });
            record(tx, &access, &page.id, "restored", payload)?;
        }
        info(tx, &page.id)
    })
}
