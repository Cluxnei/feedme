//! What the instance's admins see of the database, and that nothing people wrote is in it.

mod common;

use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World, config, text};
use feedme::db::watch::Settings;
use feedme::service::board::cards::{self, CardFilter, NewCard};
use feedme::service::database::{self, Report, Warning};
use feedme::service::overview::{self, Attention};
use feedme::service::{Actor, auth, search, workspaces};
use feedme::{App, Error};
use tower::ServiceExt;

fn world(watch: Settings) -> World {
    let w = World::new();
    let mut config = config(&w.dir);
    config.watch = watch;
    World {
        app: App::open(config).unwrap(),
        ..w
    }
}

const SECRET: &str = "xyzzy";

/// Writes and looks for a word that is nowhere in the code.
fn work(w: &World) {
    let card = NewCard {
        title: format!("Buy {SECRET}"),
        description: format!("Two {SECRET}'s; -- \"{SECRET}\""),
        labels: vec![SECRET.into()],
        ..NewCard::default()
    };
    cards::create(&w.app, &w.ana, "casa", card).unwrap();
    let filter = CardFilter {
        q: Some(SECRET.into()),
        label: Some(SECRET.into()),
        ..CardFilter::default()
    };
    let found = cards::list(&w.app, &w.ana, "casa", &filter, &Default::default()).unwrap();
    assert!(!found.items.is_empty());
    search::search(&w.app, &w.ana, "casa", SECRET, None, &Default::default()).unwrap();
}

fn runs(report: &Report, start: &str) -> (u64, u64) {
    let found = report.statements.iter().find(|s| s.sql.starts_with(start));
    let found = found.unwrap_or_else(|| panic!("no {start}"));
    (found.time.count, found.rows)
}

/// It is what an instance's admins look at, and `feedme admin status` alone told of it.
#[tokio::test]
async fn a_workspace_that_does_not_open_is_the_first_thing_there() {
    let w = World::new();
    let casa = workspaces::get(&w.app, &w.root, "casa").unwrap();
    let file = format!("workspaces/{}.db", casa.workspace.id);
    // The server saw it whole once.
    database::keep(&w.app).unwrap();
    assert_eq!(database::report(&w.app, &w.root).unwrap().warnings, []);
    let World { app, dir, root, .. } = w;
    drop(app);
    let path = dir.path().join(&file);
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[..4096].fill(b'x');
    std::fs::write(&path, bytes).unwrap();

    let app = App::open(config(&dir)).unwrap();
    let is_told = |report: Report| match &report.warnings[..] {
        [
            Warning::DoesNotOpen {
                file: of,
                workspace,
                why,
            },
        ] => {
            assert_eq!((of, workspace.as_str()), (&file, "casa"));
            assert!(why.contains("not a database"), "{why}");
        }
        other => panic!("{other:?}"),
    };
    is_told(database::report(&app, &root).unwrap());
    is_told(database::kept(&app, &Actor::System, false).unwrap());
    let overview = overview::report(&app, &root, 7, 1).unwrap();
    let closed = Attention::Closed {
        workspace: "casa".into(),
    };
    assert_eq!(overview.attention.first(), Some(&closed));

    let command = |arguments: &[&str]| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_feedme"));
        command.args(["admin", "--db"]).arg(&app.config().database);
        let output = command.args(arguments).output().unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    let said = command(&["database"]);
    let first = said.split("what is wrong:\n").nth(1).unwrap();
    assert!(
        first.starts_with("  - the workspace casa does not open: "),
        "{said}"
    );
    assert!(command(&["overview"]).contains("workspace casa does not open"));

    let session = auth::log_in(&app, "root", PASSWORD, "a").unwrap();
    for page in ["/admin/database", "/admin/overview"] {
        let request = Request::get(page)
            .header(header::COOKIE, format!("feedme_session={session}"))
            .body(Body::empty())
            .unwrap();
        let answer = feedme::http::router(app.clone()).oneshot(request).await;
        let html = text(answer.unwrap()).await;
        assert!(html.contains("does not open."), "{page}: {html}");
        assert!(html.contains("casa"), "{page}");
    }
}

#[test]
fn statements_are_counted_by_their_text_and_no_value_is_kept() {
    let w = world(Settings::default());
    work(&w);
    work(&w);
    let report = database::report(&w.app, &w.root).unwrap();
    // Each gives back the id of its entry.
    assert_eq!(runs(&report, "INSERT INTO search_entries"), (2, 2));
    // Both searches of `work`, and what is run after each: the hook hears of every one that begins again by then.
    assert_eq!(runs(&report, "WITH matches").0, 2);
    let count = |sql: &str| {
        report
            .statements
            .iter()
            .find(|s| s.sql == sql)
            .map(|s| s.time.count)
    };
    assert_eq!(count("BEGIN IMMEDIATE"), Some(2));
    assert_eq!(count("COMMIT"), Some(2));
    // What a search runs on its own tables is in its own time.
    assert!(!report.statements.iter().any(|s| s.sql.contains("'main'")));
    // SQLite's own clock has whole milliseconds, which most take a small part of.
    let short = report.statements.iter().map(|s| s.time.worst_ns);
    assert!(short.filter(|ns| (1..1_000_000).contains(ns)).count() > 5);
    let file = report.files.iter();
    let mut file = file.filter(|file| file.workspace.as_deref() == Some("casa"));
    let file = file.next().expect("a file of its own");
    assert_eq!((file.writer.held.count, file.writer.waited.count), (2, 2));
    assert!(file.most_reading >= 1 && file.reading <= 1);
    assert!(file.facts.bytes > 0 && file.facts.disk_free.is_some());
    assert!(report.files[0].facts.log_waiting_bytes.is_some());

    database::keep(&w.app).unwrap();
    database::size_tables(&w.app).unwrap();
    let kept: String = w
        .raw()
        .query_row("SELECT report FROM database_status", [], |row| row.get(0))
        .unwrap();
    assert!(kept.contains("INSERT INTO search_entries"));
    assert!(!kept.contains(SECRET), "{kept}");
    let report = database::kept(&w.app, &Actor::System, false).unwrap();
    let indexes = report
        .tables
        .iter()
        .filter(|table| table.index_of.is_some());
    assert!(indexes.count() > 0 && report.tables_at.is_some());
}

#[test]
fn a_statement_that_asks_for_rows_counts_them() {
    let w = world(Settings::default());
    for n in 0..3 {
        let card = NewCard {
            title: format!("Card {n}"),
            ..NewCard::default()
        };
        cards::create(&w.app, &w.ana, "casa", card).unwrap();
    }
    let all = CardFilter::default();
    cards::list(&w.app, &w.ana, "casa", &all, &Default::default()).unwrap();
    let report = database::report(&w.app, &w.root).unwrap();
    // Each of the board's three columns is asked, and one has them all.
    assert_eq!(runs(&report, "SELECT c.id, bo.position"), (3, 3));
}

#[test]
fn nothing_is_counted_when_it_is_off() {
    let w = world(Settings {
        on: false,
        slow: None,
    });
    work(&w);
    let report = database::report(&w.app, &w.root).unwrap();
    assert!(!report.counting && report.statements.is_empty());
    assert!(report.files[0].facts.bytes > 0);
}

#[tokio::test]
async fn the_page_promises_sizes_only_if_somebody_takes_them() {
    for (on, words) in [
        (true, "ten minutes after the server starts"),
        (false, "feedme admin database --tables"),
    ] {
        let w = world(Settings { on, slow: None });
        let session = auth::log_in(&w.app, "root", PASSWORD, "x").unwrap();
        let request = Request::builder()
            .uri("/admin/database")
            .header(header::COOKIE, format!("feedme_session={session}"));
        let page = text(w.send(request.body(Body::empty()).unwrap()).await).await;
        for each in [
            "ten minutes after the server starts",
            "feedme admin database --tables",
        ] {
            assert_eq!(page.contains(each), each == words, "{on}: {each}");
        }
        assert!(page.contains("Times the log started over"));
        assert_eq!(
            page.contains("Changes written"),
            on,
            "a count of 0 is not known"
        );
    }
}

#[test]
fn a_disk_that_fills_up_is_the_first_thing_said() {
    let w = world(Settings::default());
    let report = database::report(&w.app, &w.root).unwrap();
    let free = report.files[0].facts.disk_free.unwrap() as i64;
    assert_eq!(report.files[0].facts.a_day, None, "no days are known yet");
    // Ten days ago it had so much less that as much again fills the disk in five.
    w.raw()
        .execute(
            "INSERT INTO database_sizes VALUES ('platform.db', unixepoch() / 86400 - 10, ?1)",
            [-(free / 5 * 10)],
        )
        .unwrap();
    let report = database::report(&w.app, &w.root).unwrap();
    assert!(
        matches!(report.warnings[0], Warning::DiskFull { days: 4..=5, .. }),
        "{:?}",
        report.warnings
    );
}

#[test]
fn another_process_says_how_old_the_counts_are_and_what_became_slow() {
    let w = world(Settings::default());
    work(&w);
    // Before the server kept anything, only the sizes are known.
    let off = Settings {
        on: false,
        slow: None,
    };
    let command = |w: &World| {
        let mut config = config(&w.dir);
        config.watch = off;
        database::kept(&App::open(config).unwrap(), &Actor::System, false).unwrap()
    };
    assert!(!command(&w).counting);

    database::keep(&w.app).unwrap();
    // As the server left it ten minutes ago, about a statement that is not among those that took the most time.
    w.raw()
        .execute(
            r#"UPDATE database_status SET report = json_set(report,
                 '$.taken_at', json_extract(report, '$.taken_at') - 600000,
                 '$.warnings', json('[{"what": "became_slow", "sql": "SELECT 1", "ns": 9, "before_ns": 1},
                                      {"what": "disk_low", "file": "database", "free": 1}]'))"#,
            [],
        )
        .unwrap();
    let report = command(&w);
    assert!(report.counting && (600..660).contains(&report.seconds_old()));
    assert!(runs(&report, "INSERT INTO search_entries").0 > 0);
    let slow = |it: &&Warning| matches!(it, Warning::BecameSlow { sql, .. } if sql == "SELECT 1");
    assert_eq!(report.warnings.iter().filter(slow).count(), 1);
    let stale = |it: &Warning| matches!(it, Warning::DiskLow { free: 1, .. });
    assert!(!report.warnings.iter().any(stale), "sizes are of now");
}

/// It opens no file to write the last report, so that it stops in time with any number of them.
#[test]
fn a_server_that_stops_writes_the_last_report_if_it_saw_every_file() {
    let w = world(Settings::default());
    let kept = || -> String {
        let sql = "SELECT report FROM database_status";
        w.raw().query_row(sql, [], |row| row.get(0)).unwrap()
    };
    let next = App::open(config(&w.dir)).unwrap();
    database::keep(&next).unwrap();
    let before = kept();
    work(&w);
    // It did see them, before that work.
    w.app.workspaces().close_all();
    next.workspaces().close_all();
    next.shut_down();
    std::thread::sleep(Duration::from_millis(2));
    database::keep(&next).unwrap();
    assert_eq!(next.workspaces().open_now(), 0);
    let last = kept();
    assert_ne!(last, before);

    let new = App::open(config(&w.dir)).unwrap();
    new.shut_down();
    database::keep(&new).unwrap();
    assert_eq!(kept(), last, "it saw none, so what was known stays");
}

#[tokio::test]
async fn only_an_instance_admin_sees_it() {
    let w = world(Settings {
        slow: Some(Duration::ZERO),
        ..Settings::default()
    });
    let refused = database::report(&w.app, &w.ana).unwrap_err();
    assert!(matches!(refused, Error::Forbidden(_)), "{refused}");
    for (name, status) in [("root", StatusCode::OK), ("ana", StatusCode::NOT_FOUND)] {
        let session = auth::log_in(&w.app, name, PASSWORD, "x").unwrap();
        let request = Request::builder()
            .uri("/admin/database")
            .header(header::COOKIE, format!("feedme_session={session}"));
        let page = w.send(request.body(Body::empty()).unwrap()).await;
        assert_eq!(page.status(), status);
        let page = text(page).await;
        for words in ["Write-ahead log", "Numbers from <time"] {
            assert_eq!(page.contains(words), name == "root", "{words}");
        }
    }
}
