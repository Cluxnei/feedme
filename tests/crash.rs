//! What is left when the server is killed, or copied, in the middle of its work: the real binary, in another process.

mod common;

use std::collections::BTreeSet;
#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use common::{World, databases, serve_file};
use feedme::service::Role;
use feedme::service::board::mentions;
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
    for (n, file) in databases(folder).iter().enumerate() {
        let db = Connection::open(file).unwrap();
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
        // The first is the platform, which has nothing to search.
        if n > 0 {
            db.execute(
                "INSERT INTO search_words (search_words, rank) VALUES ('integrity-check', 1)",
                [],
            )
            .unwrap();
        }
    }
    // Everybody writes to one workspace.
    let platform = Connection::open(folder.join("platform.db")).unwrap();
    let sql = "SELECT id FROM workspaces WHERE slug = 'casa'";
    let casa: String = platform.query_row(sql, [], |row| row.get(0)).unwrap();
    let db = Connection::open(folder.join(format!("workspaces/{casa}.db"))).unwrap();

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
                let workspace = find("SELECT project_id FROM attachments WHERE id = ?1", id);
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
        .prepare("SELECT project_id, id, sha256 FROM attachments")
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

/// A request of which only the first half is sent: the server waits for the rest.
#[cfg(unix)]
fn half_a_card(address: &str, token: &str, title: &str) -> (TcpStream, Vec<u8>) {
    let body = json!({ "title": title }).to_string();
    let (first, rest) = body.as_bytes().split_at(5);
    let mut request = format!(
        "POST /api/v1/workspaces/casa/cards HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    request.extend(first);
    let mut stream = TcpStream::connect(address).unwrap();
    stream.write_all(&request).unwrap();
    (stream, rest.to_vec())
}

/// It is told to stop while agents write and two requests are half sent. One gets its answer. The other never ends, and
/// is not waited for as long as it takes.
#[cfg(unix)]
#[test]
fn a_stop_answers_what_is_under_way_and_past_its_deadline_loses_nothing() {
    let w = World::new();
    let tokens = agents(&w);
    let (mut server, address) = serve(&w.dir.path().join("test.db"));
    let (mut slow, rest) = half_a_card(&address, &tokens[0], "slow");
    let _never = half_a_card(&address, &tokens[1], "never");
    let (mut saved, ()) = while_writing(&address, &tokens, 0, |_| {
        let id = server.0.id().to_string();
        let told = Command::new("kill").args(["-TERM", &id]).status().unwrap();
        assert!(told.success());
        // It has heard once it takes nobody else.
        while TcpStream::connect(&address).is_ok() {
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    slow.write_all(&rest).unwrap();
    let mut answer = String::new();
    slow.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 201"), "{answer}");
    let body = answer.split_once("\r\n\r\n").unwrap().1;
    let card: Value = serde_json::from_str(body).unwrap();
    saved.push(Saved::Card(card["id"].as_str().unwrap().to_owned()));

    // By itself, and long after the deadline on any machine.
    let start = Instant::now();
    let status = loop {
        if let Some(status) = server.0.try_wait().unwrap() {
            break status;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "it never stops");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "{status}");
    assert_whole(w.dir.path(), &saved);
}

/// With nobody connected it has answered everybody in the moment that it is told to stop. Several times, since which of
/// the two it hears first is chance.
#[cfg(unix)]
#[test]
fn a_stop_with_nobody_connected_keeps_the_last_counts() {
    let w = World::new();
    let database = w.dir.path().join("test.db");
    let tokens = agents(&w);
    let counted = || {
        let sql = "SELECT coalesce(sum(requests), 0) FROM usage WHERE kind = 'workspace'";
        count(&w.raw(), sql)
    };
    for round in 0..8 {
        let before = counted();
        let (mut server, address) = serve(&database);
        // It keeps the counts as it starts too, and the next time a minute later.
        std::thread::sleep(Duration::from_millis(300));
        let (mut slow, rest) = half_a_card(&address, &tokens[0], "counted");
        slow.write_all(&rest).unwrap();
        let mut answer = String::new();
        slow.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 201"), "{answer}");
        drop(slow);
        std::thread::sleep(Duration::from_millis(50));
        let id = server.0.id().to_string();
        let told = Command::new("kill").args(["-TERM", &id]).status().unwrap();
        assert!(told.success() && server.0.wait().unwrap().success());
        assert_eq!(counted(), before + 1, "round {round}");
    }
}

#[test]
fn a_backup_made_while_agents_write_restores_whole() {
    let w = World::new();
    let tokens = agents(&w);
    let (server, address) = serve(&w.dir.path().join("test.db"));
    let place = tempfile::tempdir().unwrap();
    let restored = place.path().join("restored");

    // As docs/operations.md says: the databases with `feedme admin backup`, and then the directory of the files.
    let (_, before) = while_writing(&address, &tokens, 0, |saved| {
        let before: Vec<Saved> = std::mem::take(&mut *saved.lock().unwrap());
        let made = Command::new(env!("CARGO_BIN_EXE_feedme"))
            .args(["admin", "--db"])
            .arg(w.dir.path().join("test.db"))
            .args(["backup", "--to"])
            .arg(&restored)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        // Agents go on writing between the two, and during them.
        std::thread::sleep(Duration::from_millis(50));
        for workspace in std::fs::read_dir(w.dir.path().join("files")).unwrap() {
            let workspace = workspace.unwrap();
            let to = restored.join("files").join(workspace.file_name());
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
    assert_whole(&restored, &before);
    // And it is a feedme that works, for the same agents.
    let (server, address) = serve(&restored.join("test.db"));
    let card = Writer::new(&address, &tokens[0]).send("POST", "/cards", br#"{"title": "after"}"#);
    drop(server);
    assert!(card.is_some());
}

/// The upgrade of a server that is killed while it starts, and starts again: from each release of 1.x, whose one
/// database 2.x converts to a file for each workspace.
#[test]
fn an_upgrade_that_is_killed_goes_on_where_it_was() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/released");
    let releases = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path());
    let releases: Vec<_> = releases
        .filter(|path| path.join("feedme.db.gz").exists())
        .collect();
    assert!(releases.len() >= 4, "the four of 1.x: {releases:?}");
    std::thread::scope(|scope| {
        for release in &releases {
            scope.spawn(|| kill_an_upgrade_of(release));
        }
    });
}

fn kill_an_upgrade_of(release: &Path) {
    let name = release.file_name().unwrap().to_string_lossy();
    let mut old = Vec::new();
    let file = std::fs::File::open(release.join("feedme.db.gz")).unwrap();
    std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(file), &mut old).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let start = dir.path().join("start.db");
    std::fs::write(&start, &old).unwrap();
    // Its claims last hours, and a server that finds one that ran out records it, whether it upgrades or not.
    let db = Connection::open(&start).unwrap();
    let sql = "UPDATE card_claims SET expires_at = 4102444800000";
    assert!(db.execute(sql, []).unwrap() >= 1, "{name}");
    drop(db);
    let old = std::fs::read(&start).unwrap();

    /// What the databases are made of, and how many rows each table has.
    fn contents(folder: &Path) -> BTreeSet<String> {
        let mut contents = BTreeSet::new();
        for file in databases(folder) {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            let db = Connection::open(&file).unwrap();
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
                format!("{name} {table}: {rows} rows")
            };
            contents.extend(tables.into_iter().map(rows));
            contents.extend(list(
                "SELECT name || coalesce(sql, '') FROM sqlite_master
                 UNION ALL SELECT name FROM schema_migrations",
            ));
        }
        let kept = std::fs::read(folder.join("feedme.v1.db")).expect("the old database");
        assert!(kept.starts_with(b"SQLite format 3"));
        contents
    }
    let place = |n: &str| {
        let folder = dir.path().join(n);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("feedme.db"), &old).unwrap();
        folder
    };

    // The migrations, and then what a server goes on with while it listens, which it may be killed in too.
    let finish = |file: &Path| {
        let app = App::open(Config::new(file)).unwrap();
        mentions::catch_up(&app).unwrap();
    };

    let whole = place("whole");
    let start = Instant::now();
    let (server, _) = serve(&whole.join("feedme.db"));
    let time = start.elapsed();
    drop(server);
    finish(&whole.join("feedme.db"));
    let expected = contents(&whole);
    // Each workspace's file has its own.
    let rows_of = |table: &str| -> Vec<&String> {
        let table = format!(" {table}: ");
        let lines = expected.iter().filter(|line| line.contains(&table));
        lines.collect()
    };
    let empty = |lines: &[&String]| lines.iter().all(|line| line.ends_with(" 0 rows"));
    let mentions_pending = rows_of("card_mentions_pending");
    assert!(!mentions_pending.is_empty() && empty(&mentions_pending));
    // Every text is indexed, in the index of 2.x.
    for file in common::databases(&whole).iter().skip(1) {
        let apart = "SELECT count(*) FROM search_entries WHERE id NOT IN (SELECT id FROM search_words_docsize)";
        let apart: i64 = Connection::open(file)
            .unwrap()
            .query_row(apart, [], |row| row.get(0))
            .unwrap();
        assert_eq!(apart, 0);
    }

    // At a different moment of the start each time, from before the first migration to after the last.
    const MOMENTS: u32 = 12;
    for moment in 0..=MOMENTS {
        let folder = place(&moment.to_string());
        let file = folder.join("feedme.db");
        if moment < MOMENTS {
            let server = Server(common::server(&file, "127.0.0.1:0").spawn().unwrap());
            std::thread::sleep(time * moment / MOMENTS);
            drop(server);
        } else {
            // It listens only once every migration is done.
            drop(serve(&file));
        }
        finish(&file);
        assert_eq!(
            contents(&folder),
            expected,
            "{name}, killed at {moment} of {MOMENTS}"
        );
    }
}
