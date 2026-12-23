//! What the instance's admins see of the database, and that nothing people wrote is in it.

mod common;

use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World, config, text};
use feedme::db::watch::Settings;
use feedme::service::board::cards::{self, CardFilter, NewCard};
use feedme::service::database::{self, Report, Warning};
use feedme::service::{Actor, auth, search};
use feedme::{App, Error};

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
    assert_eq!(found.items.len(), 1);
    search::search(&w.app, &w.ana, "casa", SECRET, None, &Default::default()).unwrap();
}

fn runs(report: &Report, start: &str) -> (u64, u64) {
    let found = report.statements.iter().find(|s| s.sql.starts_with(start));
    let found = found.unwrap_or_else(|| panic!("no {start}"));
    (found.time.count, found.rows)
}

#[test]
fn statements_are_counted_by_their_text_and_no_value_is_kept() {
    let w = world(Settings::default());
    work(&w);
    work(&w);
    let report = database::report(&w.app, &w.root).unwrap();
    assert_eq!(runs(&report, "INSERT INTO search_entries"), (2, 0));
    // What a search runs on its own tables is in its own time.
    assert!(!report.statements.iter().any(|s| s.sql.contains("'main'")));
    let file = &report.files[0];
    assert_eq!((file.writer.held.count, file.writer.waited.count), (2, 2));
    assert!(file.most_reading >= 1 && file.reading <= 1);
    assert!(file.facts.bytes > 0 && file.facts.disk_free.is_some());
    assert!(file.facts.log_waiting_bytes.is_some());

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

#[test]
fn a_disk_that_fills_up_is_the_first_thing_said() {
    let w = world(Settings::default());
    let report = database::report(&w.app, &w.root).unwrap();
    let free = report.files[0].facts.disk_free.unwrap() as i64;
    assert_eq!(report.files[0].facts.a_day, None, "no days are known yet");
    // Ten days ago it had so much less that as much again fills the disk in five.
    w.raw()
        .execute(
            "INSERT INTO database_sizes VALUES ('database', unixepoch() / 86400 - 10, ?1)",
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
        assert_eq!(text(page).await.contains("Write-ahead log"), name == "root");
    }
}
