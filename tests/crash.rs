//! What is left when the server is killed, or copied, in the middle of its work: the real binary, in another process.

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Child;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use common::{World, serve_file};
use feedme::service::Role;
use feedme::service::board::mentions;
use feedme::service::search;
use feedme::{App, Config};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const WRITERS: usize = 4;
/// How much they save before anything happens to the server.
const ENOUGH: usize = 120;

/// Something that the server said is saved.
#[derive(Debug)]
enum Saved {
    Card(String),
    Comment(String),
    /// A page's id, and a version of it with this text at its end.
    Version(String, i64, String),
    File(String, Vec<u8>),
}

struct Writer {
    address: String,
    token: String,
    client: ureq::Agent,
}

impl Writer {
    fn new(address: &str, token: &str) -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build();
        Self {
            address: address.into(),
            token: token.into(),
            client: config.new_agent(),
        }
    }

    /// None when the server is gone before it answered: then nobody knows, and either is right.
    fn send(&self, method: &str, path: &str, body: &[u8]) -> Option<Value> {
        let url = format!("http://{}/api/v1/workspaces/casa{path}", self.address);
        let request = if method == "PATCH" {
            self.client.patch(url)
        } else {
            self.client.post(url)
        };
        let mut answer = request
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .send(body)
            .ok()?;
        let text = answer.body_mut().read_to_string().ok()?;
        assert!(answer.status().is_success(), "{method} {path}: {text}");
        Some(serde_json::from_str(&text).unwrap())
    }

    /// One change of each kind after the other, until the server is gone or it is told to stop.
    fn work(&self, name: &str, saved: &Mutex<Vec<Saved>>, stop: &AtomicBool) -> Option<()> {
        let save = |what| saved.lock().unwrap().push(what);
        let id = |answer: &Value| answer["id"].as_str().unwrap().to_owned();
        let page = json!({"title": format!("Page of {name}"), "body": "start"}).to_string();
        let page = id(&self.send("POST", "/pages", page.as_bytes())?);
        for n in 1.. {
            if stop.load(Relaxed) {
                break;
            }
            let title = json!({"title": format!("{name} {n}"), "labels": ["crash"]}).to_string();
            let card = id(&self.send("POST", "/cards", title.as_bytes())?);
            save(Saved::Card(card.clone()));

            let body = json!({"body": format!("comment {n}")}).to_string();
            let comment = self.send("POST", &format!("/cards/{card}/comments"), body.as_bytes())?;
            save(Saved::Comment(id(&comment)));

            let text = format!("line {n} of {name}");
            let edit = json!({"base_version": n, "append": text}).to_string();
            let edited = self.send("PATCH", &format!("/pages/{page}"), edit.as_bytes())?;
            save(Saved::Version(
                page.clone(),
                edited["version"].as_i64().unwrap(),
                text,
            ));

            let bytes = format!("file {n} of {name}\n").repeat(500).into_bytes();
            let path = format!("/cards/{card}/attachments?name={n}.txt");
            save(Saved::File(id(&self.send("POST", &path, &bytes)?), bytes));
        }
        Some(())
    }
}

/// Lets `WRITERS` agents write to a server, and calls `then` in the middle of it, once they have saved something.
fn while_writing<T>(
    address: &str,
    tokens: &[String],
    round: usize,
    then: impl FnOnce(&Mutex<Vec<Saved>>) -> T,
) -> (Vec<Saved>, T) {
    let saved = Mutex::new(Vec::new());
    let stop = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        for (n, token) in tokens.iter().enumerate() {
            let (saved, stop) = (&saved, &stop);
            scope.spawn(move || {
                Writer::new(address, token).work(&format!("writer {round}-{n}"), saved, stop)
            });
        }
        let _stop = Stop(&stop);
        let start = Instant::now();
        while saved.lock().unwrap().len() < ENOUGH {
            assert!(start.elapsed() < Duration::from_secs(30), "nobody writes");
            std::thread::sleep(Duration::from_millis(1));
        }
        // Not always at the same step of a change.
        std::thread::sleep(Duration::from_micros(700 * round as u64));
        then(&saved)
    });
    (saved.into_inner().unwrap(), result)
}

/// A server that does not outlive its test, which would keep whoever runs it waiting.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        // SIGKILL, or TerminateProcess: nothing of its own runs any more.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(database: &Path) -> (Server, String) {
    let (child, address) = serve_file(database, "127.0.0.1:0");
    (Server(child), address)
}

/// Tells the writers to stop, also when what they wait for goes wrong.
struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

fn count(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |row| row.get(0)).unwrap()
}

/// Everything that was answered is there, and nothing is there by half.
fn assert_whole(folder: &Path, saved: &[Saved]) {
    // Opening it is what a new start does first.
    drop(App::open(Config::new(folder.join("test.db"))).unwrap());
    let db = Connection::open(folder.join("test.db")).unwrap();
    let sound: String = db
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(sound, "ok");
    assert!(
        !db.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
    db.execute(
        "INSERT INTO search_words (search_words, rank) VALUES ('integrity-check', 1)",
        [],
    )
    .unwrap();

    // Only a row that is not there is a loss: anything else that goes wrong is a mistake in this test.
    let find = |sql: &str, id: &str| -> Option<String> {
        let found = db.query_row(sql, [id], |row| row.get(0));
        found.optional().unwrap()
    };
    for one in saved {
        let there = match one {
            Saved::Card(id) => find("SELECT id FROM cards WHERE id = ?1", id).is_some(),
            Saved::Comment(id) => find("SELECT id FROM card_comments WHERE id = ?1", id).is_some(),
            Saved::Version(id, version, text) => {
                let sql = "SELECT body FROM page_versions WHERE page_id = ?1 AND number = ";
                let body = find(&format!("{sql}{version}"), id);
                body.is_some_and(|body| body.trim_end().ends_with(text.as_str()))
            }
            Saved::File(id, bytes) => {
                let workspace = find("SELECT workspace_id FROM attachments WHERE id = ?1", id);
                workspace.is_some_and(|workspace| {
                    let file = folder.join("files").join(workspace).join(id);
                    std::fs::read(file).is_ok_and(|content| content == *bytes)
                })
            }
        };
        assert!(
            there,
            "the server said that this was saved, and it is lost: {one:?}"
        );
    }

    // A change and its event, and what the search knows, are one: also for what nobody was told of.
    for (what, of_it) in [
        (
            "cards",
            "SELECT count(*) FROM events WHERE subject_type = 'card' AND verb = 'created'",
        ),
        (
            "cards",
            "SELECT count(*) FROM search_entries WHERE kind = 'card'",
        ),
        (
            "card_comments",
            "SELECT count(*) FROM events WHERE verb = 'commented'",
        ),
        (
            "pages",
            "SELECT count(*) FROM events WHERE subject_type = 'page' AND verb = 'created'",
        ),
        (
            "pages",
            "SELECT count(*) FROM pages p JOIN page_versions v ON v.page_id = p.id AND v.number = p.version",
        ),
    ] {
        let rows = count(&db, &format!("SELECT count(*) FROM {what}"));
        assert_eq!(rows, count(&db, of_it), "{what}: {of_it}");
    }
    // The bytes were there before their row was.
    let mut files = db
        .prepare("SELECT workspace_id, id, sha256 FROM attachments")
        .unwrap();
    let files = files.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
    for (workspace, id, sha256) in files
        .unwrap()
        .map(Result::<(String, String, String), _>::unwrap)
    {
        let bytes = std::fs::read(folder.join("files").join(workspace).join(&id));
        let bytes = bytes.unwrap_or_else(|e| panic!("the file {id}: {e}"));
        let found: String = Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(found, sha256, "{id}");
    }
}

fn agents(w: &World) -> Vec<String> {
    let agent = |n| w.agent("casa", &format!("writer-{n}"), Role::Member).token;
    (0..WRITERS).map(agent).collect()
}

#[test]
fn a_killed_server_loses_nothing_that_it_answered() {
    let w = World::new();
    let tokens = agents(&w);
    let mut saved = Vec::new();
    for round in 0..6 {
        let (server, address) = serve(&w.dir.path().join("test.db"));
        let (new, ()) = while_writing(&address, &tokens, round, |_| drop(server));
        saved.extend(new);
        assert_whole(w.dir.path(), &saved);
    }
}

#[test]
fn a_backup_made_while_agents_write_restores_whole() {
    let w = World::new();
    let tokens = agents(&w);
    let (server, address) = serve(&w.dir.path().join("test.db"));
    let restored = tempfile::tempdir().unwrap();

    // As docs/operations.md says: the database with SQLite's own backup, and then the directory of the files.
    let (_, before) = while_writing(&address, &tokens, 0, |saved| {
        let before: Vec<Saved> = std::mem::take(&mut *saved.lock().unwrap());
        let live = w.raw();
        live.backup(
            "main",
            restored.path().join("test.db"),
            None::<fn(rusqlite::backup::Progress)>,
        )
        .unwrap();
        // Agents go on writing between the two, and during them.
        std::thread::sleep(Duration::from_millis(50));
        for workspace in std::fs::read_dir(w.dir.path().join("files")).unwrap() {
            let workspace = workspace.unwrap();
            let to = restored.path().join("files").join(workspace.file_name());
            std::fs::create_dir_all(&to).unwrap();
            for file in std::fs::read_dir(workspace.path())
                .unwrap()
                .map(Result::unwrap)
            {
                // An upload on its way has another name, which may be gone by now. No row knows it yet.
                let name = file.file_name();
                if !name.to_string_lossy().starts_with(".partial-") {
                    std::fs::copy(file.path(), to.join(name)).unwrap();
                }
            }
        }
        before
    });
    drop(server);

    assert!(before.len() >= ENOUGH);
    assert_whole(restored.path(), &before);
    // And it is a feedme that works, for the same agents.
    let (server, address) = serve(&restored.path().join("test.db"));
    let card = Writer::new(&address, &tokens[0]).send("POST", "/cards", br#"{"title": "after"}"#);
    drop(server);
    assert!(card.is_some());
}

/// The upgrade of a server that is killed while it starts, and starts again.
#[test]
fn an_upgrade_that_is_killed_goes_on_where_it_was() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/released/v0.1.0/feedme.db.gz");
    let mut old = Vec::new();
    let mut packed = flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap());
    std::io::Read::read_to_end(&mut packed, &mut old).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let whole = dir.path().join("whole.db");
    std::fs::write(&whole, &old).unwrap();
    // Its claims last hours, and a server that finds one that ran out records it, whether it upgrades or not.
    let db = Connection::open(&whole).unwrap();
    let sql = "UPDATE card_claims SET expires_at = 4102444800000";
    assert_eq!(db.execute(sql, []).unwrap(), 1);
    drop(db);
    let old = std::fs::read(&whole).unwrap();

    /// What the database is made of, and how many rows each table has.
    fn contents(file: &Path) -> BTreeSet<String> {
        let db = Connection::open(file).unwrap();
        let sound: String = db
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(sound, "ok");
        let list = |sql: &str| -> Vec<String> {
            let mut statement = db.prepare(sql).unwrap();
            let all = statement.query_map([], |row| row.get(0)).unwrap();
            all.map(Result::unwrap).collect()
        };
        // What the server counts of its own use, and says of its database, depends on how long it ran.
        let tables = list(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'usage%'
               AND name NOT LIKE 'overview_%' AND name NOT LIKE 'database_%'",
        );
        let rows = |table: String| {
            let rows = count(&db, &format!("SELECT count(*) FROM {table}"));
            format!("{table}: {rows} rows")
        };
        let mut contents: BTreeSet<String> = tables.into_iter().map(rows).collect();
        contents.extend(list(
            "SELECT name || coalesce(sql, '') FROM sqlite_master
             UNION ALL SELECT name FROM schema_migrations",
        ));
        contents
    }

    // The migrations, and then what a server goes on with while it listens, which it may be killed in too.
    let finish = |file: &Path| {
        let app = App::open(Config::new(file)).unwrap();
        mentions::catch_up(&app).unwrap();
        search::catch_up(&app).unwrap();
    };

    let start = Instant::now();
    let (server, _) = serve(&whole);
    let time = start.elapsed();
    drop(server);
    finish(&whole);
    let expected = contents(&whole);
    assert!(expected.contains("card_mentions_pending: 0 rows"));
    assert!(expected.contains("search_pending: 0 rows"));

    // At a different moment of the start each time, from before the first migration to after the last.
    const MOMENTS: u32 = 12;
    for moment in 0..=MOMENTS {
        let file = dir.path().join(format!("{moment}.db"));
        std::fs::write(&file, &old).unwrap();
        if moment < MOMENTS {
            let server = Server(common::server(&file, "127.0.0.1:0").spawn().unwrap());
            std::thread::sleep(time * moment / MOMENTS);
            drop(server);
        } else {
            // It listens only once every migration is done.
            drop(serve(&file));
        }
        finish(&file);
        assert_eq!(contents(&file), expected, "killed at {moment} of {MOMENTS}");
    }
}
