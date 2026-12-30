//! What the released versions made and answered, against today's code. Recorded from their own binaries by
//! scripts/record-release.py, in tests/released/.
//!
//! - Every release's databases open with today's code, with all that was in them: the one database of a 1.x is
//!   converted, and the folder of a later one, `platform.db` and a file for each workspace, is brought up to date.
//! - A client of the last release gets from today's API and MCP server what it got then, or more.

mod common;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::{Engine, engine::general_purpose::STANDARD};
use common::{PASSWORD, config, text};
use feedme::db::Home;
use feedme::service::board::comments;
use feedme::service::canvas::comments as frame_comments;
use feedme::service::usage::Limits;
use feedme::service::{Actor, Role, agents, auth, members, tokens, users, workspaces};
use feedme::{App, Config, Error, Language, http};
use flate2::read::GzDecoder;
use rusqlite::Connection;
use rusqlite::types::Value as Cell;
use serde_json::{Map, Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

const RECORD: &str = "scripts/record-release.py";

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/released")
}

type Version = (u32, u32, u32);

fn version(text: &str) -> Version {
    // A pre-release counts as its release.
    let text = text.split('-').next().unwrap();
    let numbers: Vec<u32> = text.split('.').map(|n| n.parse().unwrap()).collect();
    (numbers[0], numbers[1], numbers[2])
}

struct Release {
    name: String,
    /// By their names: `feedme.db` alone up to 1.x, and `platform.db` with `workspaces/<id>.db` from 2.0.0 on.
    databases: BTreeMap<String, Vec<u8>>,
    journal: Value,
}

/// The name of the one database of a 1.x.
const ONE_FILE: &str = "feedme.db";

fn databases(release: &Path) -> BTreeMap<String, Vec<u8>> {
    let compressed = |folder: &str| -> Vec<String> {
        let Ok(files) = std::fs::read_dir(release.join(folder)) else {
            return Vec::new();
        };
        let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
        names
            .filter_map(|name| {
                name.strip_suffix(".gz")
                    .map(|name| format!("{folder}{name}"))
            })
            .filter(|name| name.ends_with(".db"))
            .collect()
    };
    let names = compressed("").into_iter().chain(compressed("workspaces/"));
    let found: BTreeMap<_, _> = names
        .map(|name| {
            let content = unpack(&release.join(format!("{name}.gz")));
            (name, content)
        })
        .collect();
    // All of one kind or all of the other: a recording is never of both.
    let one = found.len() == 1 && found.contains_key(ONE_FILE);
    let folder = found.contains_key("platform.db") && !found.contains_key(ONE_FILE);
    assert!(
        one || folder,
        "{}: the databases are {:?}",
        release.display(),
        found.keys()
    );
    found
}

fn unpack(path: &Path) -> Vec<u8> {
    let mut content = Vec::new();
    let file = std::fs::File::open(path).unwrap();
    GzDecoder::new(file).read_to_end(&mut content).unwrap();
    content
}

/// The recorded ones, oldest first.
fn releases() -> Vec<Release> {
    let mut names: Vec<String> = std::fs::read_dir(folder())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with('v'))
        .collect();
    names.sort_by_key(|name| version(&name[1..]));
    let read = |name: String| Release {
        databases: databases(&folder().join(&name)),
        journal: serde_json::from_slice(&unpack(&folder().join(&name).join("journal.json.gz")))
            .unwrap(),
        name,
    };
    names.into_iter().map(read).collect()
}

impl Release {
    fn requests(&self) -> &[Value] {
        self.journal["requests"].as_array().unwrap()
    }

    fn is_one_file(&self) -> bool {
        self.databases.contains_key(ONE_FILE)
    }

    /// Its databases and files, as a server of that version left them.
    fn put(&self, dir: &TempDir) -> Config {
        let config = quick(dir);
        for (name, content) in &self.databases {
            // What is configured is the path of the database of 1.x, and the others are beside it.
            let path = match name.as_str() {
                ONE_FILE => config.database.clone(),
                name => dir.path().join(name),
            };
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        for (name, content) in self.journal["files"].as_object().unwrap() {
            let path = dir.path().join("files").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, STANDARD.decode(content.as_str().unwrap()).unwrap()).unwrap();
        }
        config
    }
}

/// Without the brake on many requests, which a replay is.
fn quick(dir: &TempDir) -> Config {
    let mut config = config(dir);
    config.limits = Limits {
        requests: 0,
        writes: 0,
        workspace_requests: 0,
        workspace_writes: 0,
        refused: 0,
    };
    config
}

// ---- What is in a database ----

type Rows = Vec<Vec<Cell>>;

/// Each table with its columns. What FTS5 keeps for itself is checked by FTS5.
fn tables(db: &Connection) -> BTreeMap<String, Vec<String>> {
    let sql = "SELECT m.name, c.name FROM sqlite_master m, pragma_table_info(m.name) c
        WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite_%' AND m.name NOT LIKE 'search_fts%'
          AND m.name NOT LIKE 'search_words%'
        ORDER BY m.name, c.cid";
    let mut tables = BTreeMap::<String, Vec<String>>::new();
    let mut statement = db.prepare(sql).unwrap();
    let names = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
    for (table, column) in names.unwrap().map(Result::unwrap) {
        tables.entry(table).or_default().push(column);
    }
    tables
}

fn rows(db: &Connection, table: &str, columns: &[String]) -> Rows {
    let columns = columns.join(", ");
    let sql = format!("SELECT {columns} FROM {table} ORDER BY {columns}");
    let mut statement = db.prepare(&sql).unwrap_or_else(|e| panic!("{table}: {e}"));
    let count = statement.column_count();
    let rows = statement.query_map([], |row| (0..count).map(|i| row.get(i)).collect());
    rows.unwrap().map(Result::unwrap).collect()
}

/// `index` is its search index, if it has one: `search_fts` of 1.x, or `search_words`.
fn assert_sound(db: &Connection, name: &str, index: Option<&str>) {
    let problems: String = db
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(problems, "ok", "{name}: integrity_check");
    let mut orphans = db.prepare("PRAGMA foreign_key_check").unwrap();
    assert!(!orphans.exists([]).unwrap(), "{name}: foreign_key_check");
    let Some(index) = index else {
        return;
    };
    // The index is whole. That it finds what it did is asked below.
    db.execute(
        &format!("INSERT INTO {index} ({index}, rank) VALUES ('integrity-check', 1)"),
        [],
    )
    .unwrap_or_else(|e| panic!("{name}: the search index: {e}"));
}

/// A migration that means to change what was there says so here, with the reason: `(table, column)`.
const CHANGED_ON_PURPOSE: &[(&str, &str)] = &[
    // 0103_card_texts: a card's comments left its entry of the search index, and have their own. The searches of
    // before are made again below, and find the same.
    ("search_entries", "body"),
];

/// The rows of a table of 1.x wherever 2.x has them, as 1.x had them. Not by asking src/split, which says so itself.
fn rows_now(folder: &Path, table: &str, columns: &[String]) -> Rows {
    let mut found = Rows::new();
    for file in common::databases(folder) {
        let db = Connection::open(file).unwrap();
        let there = tables(&db);
        let of_accounts = table == "events" && there.contains_key("account_events");
        let name = if of_accounts { "account_events" } else { table };
        let Some(now) = there.get(name) else {
            continue;
        };
        let renamed = |column: &String| match column.as_str() {
            "workspace_id" if of_accounts => "NULL".to_owned(),
            "workspace_id" if !now.contains(column) => "project_id".to_owned(),
            _ => column.clone(),
        };
        let columns: Vec<String> = columns.iter().map(renamed).collect();
        found.extend(rows(&db, name, &columns));
    }
    found
}

/// Whether two lists have the same rows as often, whatever their order.
fn assert_same_rows(mut is: Rows, was: &Rows, what: &str) {
    let mut was = was.clone();
    is.sort_by_cached_key(|row| format!("{row:?}"));
    was.sort_by_cached_key(|row| format!("{row:?}"));
    assert_eq!(is, was, "{what}");
}

/// Only a migration fills these, or a decision that is carried out at once, and the server empties them: no release
/// leaves a row in them.
const EMPTIED_BY_THE_SERVER: &[&str] = &["card_mentions_pending", "search_pending", "tasks"];

/// Where the platform of an instance came from, which only the conversion of a 1.x writes.
const ONLY_OF_A_CONVERSION: &str = "settings";

/// Each table of a database with its columns and rows, but what a migration means to change.
fn contents(db: &Connection) -> Vec<(String, Vec<String>, Rows)> {
    let of = |(table, mut columns): (String, Vec<String>)| {
        columns.retain(|column| !CHANGED_ON_PURPOSE.contains(&(&table, column)));
        let rows = rows(db, &table, &columns);
        (table, columns, rows)
    };
    tables(db).into_iter().map(of).collect()
}

/// From 2.0.0 on: the folder is opened as it is, and each of its files keeps what it had.
fn a_folder_is_upgraded(release: &Release) {
    let name = &release.name;
    let dir = tempfile::tempdir().unwrap();
    let config = release.put(&dir);
    let files = common::databases(dir.path());
    assert!(files.len() > 2, "{name}: one workspace proves too little");

    // A table of the workspaces' files needs a row in one of them: what one does not use, another does.
    let mut filled = BTreeMap::<(bool, String), bool>::new();
    let mut before = Vec::new();
    for (n, file) in files.iter().enumerate() {
        let contents = contents(&Connection::open(file).unwrap());
        for (table, _, rows) in &contents {
            *filled.entry((n == 0, table.clone())).or_default() |= !rows.is_empty();
        }
        before.push((file, contents));
    }
    for ((_, table), filled) in filled {
        assert!(
            filled
                || table == ONLY_OF_A_CONVERSION
                || EMPTIED_BY_THE_SERVER.contains(&table.as_str()),
            "{name}: {table} is empty, and so proves nothing"
        );
    }

    let platform = Connection::open(&files[0]).unwrap();
    let mut statement = platform.prepare("SELECT slug FROM workspaces").unwrap();
    let slugs: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();

    // Twice: starting again changes nothing.
    for _ in 0..2 {
        let app = App::open(config.clone()).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        // A workspace's file is brought up to date when it is first asked for.
        for slug in &slugs {
            app.read(&Actor::System, slug, Role::Viewer, |_, _| Ok(()))
                .unwrap_or_else(|e| panic!("{name}: {slug}: {e:?}"));
        }
        drop(app);
        assert_eq!(common::databases(dir.path()), files, "{name}");
        for (n, (file, before)) in before.iter().enumerate() {
            let db = Connection::open(file).unwrap();
            assert_sound(&db, name, (n > 0).then_some("search_words"));
            for (table, columns, was) in before {
                let is = rows(&db, table, columns);
                // A migration may add entries to the index, and is itself added to those that were applied.
                if ["search_entries", "schema_migrations"].contains(&table.as_str()) {
                    assert!(was.iter().all(|row| is.contains(row)), "{name}: {table}");
                } else {
                    assert_eq!(&is, was, "{name}: {table}");
                }
            }
        }
    }
}

#[test]
fn a_database_of_every_release_is_upgraded_with_everything_in_it() {
    for release in releases() {
        if !release.is_one_file() {
            a_folder_is_upgraded(&release);
            continue;
        }
        let name = &release.name;
        let dir = tempfile::tempdir().unwrap();
        let config = release.put(&dir);

        let old = Connection::open(&config.database).unwrap();
        let before = contents(&old);
        for (table, _, rows) in &before {
            assert!(
                !rows.is_empty() || EMPTIED_BY_THE_SERVER.contains(&table.as_str()),
                "{name}: {table} is empty, and so proves nothing"
            );
        }
        drop(old);

        // Twice: starting again changes nothing.
        for _ in 0..2 {
            drop(App::open(config.clone()).unwrap_or_else(|e| panic!("{name}: {e:?}")));
            for (n, file) in common::databases(dir.path()).iter().enumerate() {
                assert_sound(
                    &Connection::open(file).unwrap(),
                    name,
                    (n > 0).then_some("search_words"),
                );
            }
            for (table, columns, was) in &before {
                let is = rows_now(dir.path(), table, columns);
                match table.as_str() {
                    // Of the database of 1.x, which is looked at below.
                    "schema_migrations" => {}
                    // A migration may add entries to the index.
                    "search_entries" => {
                        assert!(was.iter().all(|row| is.contains(row)), "{name}: {table}");
                    }
                    _ => assert_same_rows(is, was, &format!("{name}: {table}")),
                }
            }
        }

        // And back: the last 1.x has all of it again.
        feedme::split::undo(&Home::new(&config.database)).unwrap();
        let back = Connection::open(&config.database).unwrap();
        assert_sound(&back, name, Some("search_fts"));
        for (table, columns, was) in &before {
            let is = rows(&back, table, columns);
            // A migration adds its own name, and may add entries to the index.
            if matches!(table.as_str(), "schema_migrations" | "search_entries") {
                assert!(was.iter().all(|row| is.contains(row)), "{name}: {table}");
            } else {
                assert_eq!(&is, was, "{name}: {table}");
            }
        }
    }
}

// ---- Asking again ----

/// A slug keeps the letters of any script, and an address has them as `%XX`.
fn encoded(path: &str) -> String {
    path.bytes()
        .map(|byte| match byte {
            0..128 => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

async fn ask(router: &Router, token: &str, entry: &Value) -> (StatusCode, Value) {
    let path = entry["path"].as_str().unwrap();
    let body = match (&entry["content"], &entry["body"]) {
        (Value::String(content), _) => Body::from(STANDARD.decode(content).unwrap()),
        (_, Value::Null) => Body::empty(),
        (_, body) => Body::from(body.to_string()),
    };
    let request = Request::builder()
        .method(entry["method"].as_str().unwrap())
        .uri(format!("/api/v1{}", encoded(path)))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let text = text(response).await;
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn ask_mcp(router: &Router, token: &str, method: &str, params: Value) -> Value {
    let message = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header(header::HOST, "feedme.example.com")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2025-06-18")
        .body(Body::from(message.to_string()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let text = text(response).await;
    let mut answer: Value = serde_json::from_str(&text).unwrap_or_else(|_| panic!("{text}"));
    answer["result"].take()
}

/// Compares an answer with the recorded one: all that was there has to be there still, and more may be.
/// Ids, secrets and cursors are other ones in a replay: it learns them, to use them in the next requests.
#[derive(Default)]
struct Comparison {
    /// Another instance is asked, so ids and times are others too.
    replay: bool,
    learned: HashMap<String, String>,
    /// Where they differ, in words that are the same for every item of a list.
    differences: BTreeSet<String>,
}

fn is_id(text: &str) -> bool {
    text.len() == 36 && text.bytes().filter(|byte| *byte == b'-').count() == 4
}

fn is_time(text: &str) -> bool {
    text.len() >= 20 && text.ends_with('Z') && text.as_bytes()[10] == b'T'
}

impl Comparison {
    fn compare(&mut self, at: &str, was: &Value, is: &Value) {
        let field = at.rsplit('.').next().unwrap();
        match (was, is) {
            (Value::Object(was), Value::Object(is)) => {
                for (key, was) in was {
                    let at = format!("{at}.{key}");
                    match is.get(key) {
                        Some(is) => self.compare(&at, was, is),
                        None => _ = self.differences.insert(format!("{at} is gone")),
                    }
                }
            }
            // There may be events that there were not. The recorded ones are among them, in the same order.
            (Value::Array(was), Value::Array(is)) if self.replay && at.contains("/events") => {
                let kind =
                    |event: &Value| (event["verb"].clone(), event["subject"]["type"].clone());
                let mut now = is.iter();
                for was in was {
                    match now.find(|is| kind(is) == kind(was)) {
                        Some(is) => self.compare(&format!("{at}[]"), was, is),
                        // Pushed out of the page by newer ones.
                        None if is.len() == 100 => break,
                        None => {
                            let (verb, subject) = kind(was);
                            self.differences
                                .insert(format!("{at}: no event {subject} {verb}"));
                        }
                    }
                }
            }
            (Value::Array(was), Value::Array(is)) => {
                if was.len() != is.len() {
                    let lengths = format!("{at} has {} items, and had {}", is.len(), was.len());
                    self.differences.insert(lengths);
                }
                for (was, is) in was.iter().zip(is) {
                    self.compare(&format!("{at}[]"), was, is);
                }
            }
            (Value::String(was), Value::String(is))
                if field == "next_cursor"
                    || self.replay
                        && (matches!(field, "secret" | "prefix") && was.starts_with("fdm_")
                            || field == "code" && was.starts_with("fdc_")
                            || field == "reference"
                            || is_id(was) && is_id(is)) =>
            {
                self.learned.insert(was.clone(), is.clone());
            }
            (Value::String(was), Value::String(is))
                if self.replay && is_time(was) && is_time(is) => {}
            // Asking is a sign of life: it moves on.
            (Value::String(was), Value::String(is))
                if matches!(field, "last_seen_at" | "last_used_at")
                    && is_time(was)
                    && is_time(is) => {}
            // An excerpt to read, from wherever the words are found.
            (Value::String(_), Value::String(_)) if field == "snippet" => {}
            // Of an event.
            (Value::Number(_), Value::Number(_)) if self.replay && field == "id" => {}
            _ if was == is => {}
            // Not the text itself, which may be long, unless it is what a program reads: a code, a kind.
            _ => {
                _ = self
                    .differences
                    .insert(format!("{at} is {is}, and was {was}"))
            }
        }
    }

    /// The recorded request, with what stands now for the ids that were in it.
    fn translate(&self, request: &Value) -> Value {
        match request {
            Value::String(text) => {
                let mut text = text.clone();
                for (was, is) in &self.learned {
                    if text.contains(was.as_str()) {
                        text = text.replace(was, is);
                    }
                }
                Value::String(text)
            }
            Value::Array(items) => items.iter().map(|item| self.translate(item)).collect(),
            Value::Object(fields) => {
                let fields = fields.iter();
                Value::Object(
                    fields
                        .map(|(k, v)| (k.clone(), self.translate(v)))
                        .collect(),
                )
            }
            other => other.clone(),
        }
    }

    /// A refusal is told by its status, its code and its field. Its message is for people, and may improve.
    fn compare_answer(&mut self, entry: &Value, status: StatusCode, is: &Value) {
        let request = format!("{} {}", entry["method"].as_str().unwrap(), pattern(entry));
        let was = &entry["answer"];
        if entry["status"] != status.as_u16() {
            let status = status.as_u16();
            let difference = format!(
                "{request} answers {status}, and answered {}",
                entry["status"]
            );
            self.differences.insert(difference);
        } else if let Some(error) = was.get("error") {
            let mut error = error.as_object().unwrap().clone();
            error.remove("message");
            self.compare(&format!("{request} error"), &error.into(), &is["error"]);
        } else {
            self.compare(&request, was, is);
        }
    }
}

/// The path without what is only of this request: `/workspaces/casa/cards/{…}/comments?limit`.
fn pattern(entry: &Value) -> String {
    let path = entry["path"].as_str().unwrap();
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let mut parts = Vec::new();
    for (index, part) in path.split('/').enumerate() {
        let after_a_collection = index >= 4 && index % 2 == 0 && part != "claim";
        parts.push(if after_a_collection { "{…}" } else { part });
    }
    let names = query.split('&').map(|pair| pair.split('=').next().unwrap());
    let names = names.collect::<Vec<_>>().join("&");
    let mark = if names.is_empty() { "" } else { "?" };
    format!("{}{mark}{names}", parts.join("/"))
}

#[tokio::test]
async fn every_release_s_agents_and_people_find_their_work_after_an_upgrade() {
    for release in releases() {
        let name = &release.name;
        let dir = tempfile::tempdir().unwrap();
        let config = release.put(&dir);
        // Claims last hours, and the recording is older. The test is that they are kept while they last.
        let claims = if release.is_one_file() {
            vec![config.database.clone()]
        } else {
            common::databases(dir.path()).split_off(1)
        };
        for file in claims {
            Connection::open(file)
                .unwrap()
                .execute("UPDATE card_claims SET expires_at = 4102444800000", [])
                .unwrap();
        }
        let app = App::open(config).unwrap();
        let router = http::router(app.clone());

        let mut comparison = Comparison::default();
        let mut asked = 0;
        for entry in release.requests() {
            if entry["final"] != true {
                continue;
            }
            // Tokens from before the upgrade: agents go on without a new one.
            let token = release.journal["tokens"][entry["as"].as_str().unwrap()].as_str();
            let mut request = comparison.translate(entry);
            if entry["path"].as_str().unwrap().contains("cursor=") {
                request["answer"]["next_cursor"] = entry["answer"]["next_cursor"].clone();
            }
            let (status, answer) = ask(&router, token.unwrap(), &request).await;
            comparison.compare_answer(entry, status, &answer);
            asked += 1;
        }
        assert!(asked > 100, "{name}: only {asked} requests were compared");
        comparison
            .differences
            .retain(|difference| !difference.contains("claim.expires_at is"));
        assert!(
            comparison.differences.is_empty(),
            "after an upgrade from {name}, the API answers less or something else:\n{:#?}",
            comparison.differences
        );

        for username in ["ana", "rui"] {
            auth::log_in(&app, username, PASSWORD, "test")
                .unwrap_or_else(|e| panic!("{name}: {username} cannot log in: {e:?}"));
        }
        assert!(auth::log_in(&app, "ana", "another password", "test").is_err());
        // Nobody comes back by an upgrade.
        for username in release.journal["banned"].as_array().into_iter().flatten() {
            let username = username.as_str().unwrap();
            let refused = auth::log_in(&app, username, PASSWORD, "test");
            assert!(
                matches!(refused, Err(Error::Suspended(_))),
                "{name}: {username} is not banned"
            );
        }
        let gone = release.journal["tokens"]["antigo"].as_str().unwrap();
        let me = json!({"method": "GET", "path": "/me"});
        assert_eq!(ask(&router, gone, &me).await.0, StatusCode::UNAUTHORIZED);
    }
}

/// What a list that the release answered has today, asked for again: the keys of its cards, or the ids of the rest.
/// The same as then, and never nothing, which would prove nothing.
async fn listed(router: &Router, release: &Release, path: &str) -> Vec<Value> {
    let name = &release.name;
    let recorded = release
        .requests()
        .iter()
        .find(|entry| entry["final"] == true && entry["path"] == path)
        .unwrap_or_else(|| panic!("{name}: the recording has no {path}: see {RECORD}"));
    let token = &release.journal["tokens"][recorded["as"].as_str().unwrap()];
    let (status, answer) = ask(router, token.as_str().unwrap(), recorded).await;
    assert_eq!(status, StatusCode::OK, "{name}: {path}: {answer}");
    let items = |answer: &Value| -> Vec<Value> {
        let items = answer["items"].as_array().unwrap().iter();
        items.cloned().collect()
    };
    let ids = |items: &[Value]| -> Vec<Value> {
        let id = |item: &Value| item.get("key").unwrap_or(&item["id"]).clone();
        items.iter().map(id).collect()
    };
    let now = items(&answer);
    assert_eq!(
        ids(&now),
        ids(&items(&recorded["answer"])),
        "{name}: {path}"
    );
    assert!(!now.is_empty(), "{name}: {path} has nothing");
    now
}

/// From 2.3.0 on a recording has a workspace with several projects, one of them archived: today's code gives each of
/// them the boards, cards and pages that its release did, and from 2.4.0 on the canvases with their frames.
#[tokio::test]
async fn every_project_of_a_release_keeps_its_boards_cards_and_pages() {
    let mut checked = 0;
    for release in releases() {
        if version(&release.name[1..]) < (2, 3, 0) {
            continue;
        }
        let name = &release.name;
        let dir = tempfile::tempdir().unwrap();
        let router = http::router(App::open(release.put(&dir)).unwrap());
        let projects = "/workspaces/casa/projects";
        let open = listed(&router, &release, projects).await;
        let archived = format!("{projects}?archived=true");
        let archived = listed(&router, &release, &archived).await;
        assert!(open.len() > 1, "{name}: one project proves too little");

        for project in open.iter().chain(&archived) {
            let slug = project["slug"].as_str().unwrap();
            let of = |list: &str| format!("/workspaces/casa/{list}?project={slug}");
            if version(&release.name[1..]) >= (2, 4, 0) {
                // What is in an archived project is archived with it.
                let gone = !project["archived_at"].is_null();
                let (canvases, frames) = if gone {
                    ("&archived=true", "?archived=true")
                } else {
                    ("", "")
                };
                let canvases = format!("{}{canvases}", of("canvases"));
                for canvas in listed(&router, &release, &canvases).await {
                    let canvas = canvas["slug"].as_str().unwrap();
                    let path = format!("/workspaces/casa/canvases/{canvas}/frames{frames}");
                    listed(&router, &release, &path).await;
                }
            }
            if project["archived_at"].is_null() {
                for list in ["boards", "cards", "pages"] {
                    listed(&router, &release, &of(list)).await;
                }
                continue;
            }
            let pages = format!("{}&archived=true", of("pages"));
            listed(&router, &release, &pages).await;
            let boards = format!("{}&archived=true", of("boards"));
            // Its cards are in no list but those of its boards.
            for board in listed(&router, &release, &boards).await {
                let board = board["id"].as_str().unwrap();
                let cards = format!("/workspaces/casa/cards?board={board}");
                listed(&router, &release, &cards).await;
            }
        }
        checked += 1;
    }
    assert!(checked > 0, "no recording has projects");
}

// ---- The contract ----

/// What a tool takes: all it took is taken still, and nothing new has to be given.
fn compare_schema(at: &str, was: &Value, is: &Value, differences: &mut BTreeSet<String>) {
    let empty = Map::new();
    let (was, is) = (
        was.as_object().unwrap_or(&empty),
        is.as_object().unwrap_or(&empty),
    );
    let strings = |schema: &Map<String, Value>, key: &str| -> BTreeSet<String> {
        let list = schema.get(key).and_then(Value::as_array);
        list.into_iter().flatten().map(Value::to_string).collect()
    };
    for key in was.keys().chain(is.keys()).collect::<BTreeSet<_>>() {
        let (before, now) = (was.get(key), is.get(key));
        match key.as_str() {
            "description" | "title" | "$schema" | "default" => {}
            "properties" => {
                for (name, schema) in before.and_then(Value::as_object).unwrap_or(&empty) {
                    match now.and_then(|now| now.get(name)) {
                        Some(now) => {
                            compare_schema(&format!("{at}.{name}"), schema, now, differences)
                        }
                        None => _ = differences.insert(format!("{at}.{name} is gone")),
                    }
                }
            }
            "items" => {
                let (before, now) = (before.unwrap_or(&Value::Null), now.unwrap_or(&Value::Null));
                compare_schema(&format!("{at}[]"), before, now, differences);
            }
            "required" => {
                for name in strings(is, key).difference(&strings(was, key)) {
                    differences.insert(format!("{at} requires {name}"));
                }
            }
            // Any value was taken, and now only these are. The other way round, a limit is gone.
            "enum" if before.is_none() => {
                let values = now.unwrap();
                differences.insert(format!("{at} only takes {values}"));
            }
            "enum" if now.is_none() => {}
            "enum" => {
                for value in strings(was, key).difference(&strings(is, key)) {
                    differences.insert(format!("{at} does not take {value}"));
                }
            }
            _ if before == now => {}
            // A limit that is no more.
            _ if now.is_none() && key != "type" => {}
            _ => {
                let shown =
                    |value: Option<&Value>| value.map_or("nothing".into(), Value::to_string);
                let (before, now) = (shown(before), shown(now));
                differences.insert(format!("{at}: {key} is {now}, and was {before}"));
            }
        }
    }
}

#[test]
fn a_tool_that_takes_less_than_it_did_is_noticed() {
    let differences = |was: Value, is: Value| -> Vec<String> {
        let mut found = BTreeSet::new();
        let tool = |kind: Value| json!({ "type": "object", "properties": { "kind": kind } });
        compare_schema("tool", &tool(was), &tool(is), &mut found);
        found.into_iter().collect()
    };
    let text = || json!({ "type": "string" });
    let of = |values: &[&str]| json!({ "type": "string", "enum": values });

    assert_eq!(
        differences(text(), of(&["a"])),
        [r#"tool.kind only takes ["a"]"#]
    );
    assert_eq!(
        differences(of(&["a", "b"]), of(&["a"])),
        [r#"tool.kind does not take "b""#]
    );
    let short = json!({ "type": "string", "maxLength": 5 });
    assert_eq!(differences(text(), short.clone()).len(), 1);
    assert_eq!(differences(text(), json!({ "type": "integer" })).len(), 1);
    // Taking more is no difference.
    for (was, is) in [
        (of(&["a"]), text()),
        (of(&["a"]), of(&["a", "b"])),
        (short, text()),
    ] {
        assert!(differences(was, is).is_empty());
    }

    let mut found = BTreeSet::new();
    let one = json!({ "properties": { "a": text() } });
    let two = json!({ "properties": { "a": text(), "b": text() } });
    compare_schema("tool", &one, &two, &mut found);
    assert!(found.is_empty(), "{found:?}");
    compare_schema("tool", &two, &one, &mut found);
    assert_eq!(found.pop_first().unwrap(), "tool.b is gone");
    let needed = json!({ "properties": { "a": text(), "b": text() }, "required": ["b"] });
    compare_schema("tool", &two, &needed, &mut found);
    assert_eq!(found.pop_first().unwrap(), r#"tool requires "b""#);
}

/// A new instance, with what the recording made at the command line.
fn new_instance(dir: &TempDir, release: &Release) -> (App, HashMap<String, String>) {
    let app = App::open(quick(dir)).unwrap();
    let user = |username: &str, display_name: Option<&str>, is_admin| {
        let new = users::NewUser {
            username: username.into(),
            display_name: display_name.map(Into::into),
            password: PASSWORD.into(),
            is_admin,
        };
        Actor::user(users::create(&app, &Actor::System, new).unwrap().id)
    };
    let ana = user("ana", Some("Ana Líma"), true);
    user("rui", None, false);
    for slug in ["casa", "loja"] {
        // As the command line does without a name.
        workspaces::create(&app, &ana, slug, slug, Language::English).unwrap();
    }
    members::set(&app, &Actor::System, "casa", "rui", Role::Viewer).unwrap();
    let mut tokens = HashMap::new();
    for (slug, name) in [("casa", "maestro"), ("loja", "vendas")] {
        agents::create(&app, &ana, slug, name, Role::Admin).unwrap();
        let token = tokens::create(&app, &ana, slug, name, "cli")
            .unwrap()
            .secret;
        tokens.insert(name.to_owned(), token);
    }
    // The others' tokens are in the answers.
    for (name, token) in release.journal["tokens"].as_object().unwrap() {
        let token = token.as_str().unwrap().to_owned();
        tokens.entry(name.clone()).or_insert(token);
    }
    (app, tokens)
}

#[tokio::test]
async fn a_client_of_the_last_release_still_gets_what_it_got() {
    let release = releases().pop().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (app, tokens) = new_instance(&dir, &release);
    let router = http::router(app.clone());
    let mut comparison = Comparison {
        replay: true,
        ..Comparison::default()
    };

    for entry in release.requests() {
        let request = comparison.translate(entry);
        let token = |name: &Value| {
            let token = &tokens[name.as_str().unwrap()];
            comparison.learned.get(token).unwrap_or(token).clone()
        };
        if let Some(tools) = entry.get("tools") {
            let token = token(&json!("codex"));
            let now = ask_mcp(&router, &token, "tools/list", json!({})).await;
            for was in tools.as_array().unwrap() {
                let at = format!("the MCP tool {}", was["name"].as_str().unwrap());
                let mut now = now["tools"].as_array().unwrap().iter();
                match now.find(|tool| tool["name"] == was["name"]) {
                    Some(now) => compare_schema(
                        &at,
                        &was["inputSchema"],
                        &now["inputSchema"],
                        &mut comparison.differences,
                    ),
                    None => _ = comparison.differences.insert(format!("{at} is gone")),
                }
            }
        } else if let Some(tool) = entry.get("tool") {
            let token = token(&entry["as"]);
            let params = json!({"name": tool, "arguments": request["arguments"]});
            let answer = ask_mcp(&router, &token, "tools/call", params).await;
            // The text is for a model to read, and may change.
            if answer["isError"].as_bool().unwrap_or(false) != entry["refused"] {
                let difference =
                    format!("the MCP tool {tool} with {}: {answer}", entry["arguments"]);
                comparison.differences.insert(difference);
            }
        } else if let Some(person) = entry.get("person") {
            let person = users::by_username(&app, &Actor::System, person.as_str().unwrap());
            let actor = Actor::user(person.unwrap().id);
            let body = entry["comment"].as_str().unwrap().into();
            // On a frame, whose id is another in this instance, or on a card.
            if let Some(frame) = request["frame"].as_str() {
                let new = frame_comments::NewComment {
                    body,
                    x: entry["x"].as_f64(),
                    y: entry["y"].as_f64(),
                    ..Default::default()
                };
                frame_comments::create(&app, &actor, "casa", frame, new).unwrap();
            } else {
                let card = entry["card"].as_str().unwrap();
                comments::create(&app, &actor, "casa", card, body).unwrap();
            }
        } else {
            let token = token(&entry["as"]);
            let (status, answer) = ask(&router, &token, &request).await;
            comparison.compare_answer(entry, status, &answer);
        }
    }

    let file = folder().join("breaking.txt");
    let declared = std::fs::read_to_string(&file).unwrap();
    let declared: BTreeSet<&str> = declared
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let found = &comparison.differences;
    let undeclared: Vec<_> = found
        .iter()
        .filter(|d| !declared.contains(d.as_str()))
        .collect();
    assert!(
        undeclared.is_empty(),
        "\n\nThis would break a client of {}, which is what people run:\n\n  {}\n\n\
         Keep what was there and add beside it. If it has to break, copy these lines into\n\
         tests/released/breaking.txt with the reason above them, and give the pull request a title with \
         a `!`, like `feat!: …`.\n",
        release.name,
        undeclared
            .iter()
            .map(|d| d.as_str())
            .collect::<Vec<_>>()
            .join("\n  "),
    );
    let stale: Vec<_> = declared
        .iter()
        .filter(|line| !found.contains(**line))
        .collect();
    assert!(
        stale.is_empty(),
        "tests/released/breaking.txt has lines that are not so, or not any more: {stale:#?}"
    );
}

#[test]
fn every_release_before_this_version_is_recorded() {
    let changelog = Path::new(env!("CARGO_MANIFEST_DIR")).join("CHANGELOG.md");
    let changelog = std::fs::read_to_string(changelog).unwrap();
    let current = version(env!("CARGO_PKG_VERSION"));
    let recorded: BTreeSet<Version> = releases().iter().map(|r| version(&r.name[1..])).collect();
    let mut found = 0;
    for line in changelog.lines() {
        // `## 1.0.0 (2026-12-22)`, or with a link: `## [1.1.0](…) (2027-01-10)`.
        let Some(heading) = line.strip_prefix("## ") else {
            continue;
        };
        let number = heading.trim_start_matches('[');
        let end = number.find(|c: char| !c.is_ascii_digit() && c != '.');
        let released = version(&number[..end.unwrap_or(number.len())]);
        found += 1;
        // The current one may be the release that this very change makes.
        assert!(
            released >= current || recorded.contains(&released),
            "{released:?} is released and has no recording. Run {RECORD}, and commit what it writes"
        );
    }
    assert!(found >= 2, "no versions were found in CHANGELOG.md");
}
