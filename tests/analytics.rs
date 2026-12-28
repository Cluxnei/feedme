//! Who did what: what counts as each number, for whom, from when, and who may see it.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::service::analytics::{self, Grouping, Measure, Period, Report};
use feedme::service::auth::log_in;
use feedme::service::board::boards::{self, ColumnPatch, NewColumn};
use feedme::service::board::cards::{self, CardPatch, NewCard};
use feedme::service::board::claims::{self, ClaimRequest};
use feedme::service::board::{Kind, comments};
use feedme::service::projects::{self, NewProject};
use feedme::service::wiki::{self, Edit, NewPage, Restore};
use feedme::service::{Actor, Role, members};
use feedme::time::Timestamp;

fn at(time: &str) -> Timestamp {
    let at: jiff::Timestamp = time.parse().unwrap();
    Timestamp(at.as_millisecond())
}

/// Does something as if it were `time`: whatever it records happened then.
fn when<T>(w: &World, time: &str, act: impl FnOnce() -> T) -> T {
    let file = w.raw_of("casa");
    let last = "SELECT coalesce(max(id), 0) FROM events";
    let last: i64 = file.query_row(last, [], |row| row.get(0)).unwrap();
    let done = act();
    file.execute_batch("DROP TRIGGER IF EXISTS events_no_update")
        .unwrap();
    let sql = "UPDATE events SET created_at = ?1 WHERE id > ?2";
    assert!(file.execute(sql, (at(time), last)).unwrap() > 0);
    done
}

fn add(w: &World, actor: &Actor, title: &str) -> String {
    let new = NewCard {
        title: title.into(),
        ..NewCard::default()
    };
    cards::create(&w.app, actor, "casa", new).unwrap().key
}

fn put(w: &World, actor: &Actor, card: &str, column: &str) {
    let patch = CardPatch {
        column: Some(column.into()),
        ..CardPatch::default()
    };
    cards::update(&w.app, actor, "casa", card, patch).unwrap();
}

fn page(w: &World, actor: &Actor, slug: &str) {
    let new = NewPage {
        title: slug.into(),
        slug: Some(slug.into()),
        ..NewPage::default()
    };
    wiki::create(&w.app, actor, "casa", new).unwrap();
}

fn edit(w: &World, actor: &Actor, slug: &str, base_version: i64, body: &str) {
    let edit = Edit {
        base_version,
        body: Some(body.into()),
        ..Edit::default()
    };
    wiki::edit(&w.app, actor, "casa", slug, edit).unwrap();
}

fn column(w: &World, board: &str, name: &str, kind: Kind) {
    let new = NewColumn {
        name: name.into(),
        kind,
        place: None,
    };
    boards::create_column(&w.app, &w.root, "casa", board, new).unwrap();
}

fn counts(of: impl Fn(Measure) -> i64) -> [i64; 5] {
    Measure::EVERY.map(of)
}

fn all(w: &World) -> Report {
    analytics::report(&w.app, &w.rui, "casa", Period::All, Measure::default()).unwrap()
}

/// Each author with their numbers, in the order they are shown.
fn ranking(report: &Report) -> Vec<(&str, [i64; 5])> {
    let rows = report.authors.iter();
    rows.map(|row| (&*row.author.name, counts(|measure| row.counts.of(measure))))
        .collect()
}

#[test]
fn each_author_has_their_own_numbers() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member).actor;
    let helper = w.agent("casa", "helper", Role::Member).actor;
    for title in ["a", "b", "c"] {
        add(&w, &bot, title);
    }
    add(&w, &w.ana, "d");
    // One with a claim, and one by hand.
    let request = ClaimRequest {
        card: Some("CAS-1".into()),
        ..ClaimRequest::default()
    };
    claims::claim(&w.app, &helper, "casa", request).unwrap();
    claims::complete(&w.app, &helper, "casa", "CAS-1").unwrap();
    put(&w, &w.ana, "CAS-2", "Feito");
    page(&w, &bot, "guide");
    edit(&w, &w.ana, "guide", 1, "Longer");
    edit(&w, &helper, "guide", 2, "Longer still");
    edit(&w, &helper, "guide", 3, "Shorter");
    for (actor, body) in [(&w.ana, "One"), (&w.ana, "Two"), (&bot, "Three")] {
        comments::create(&w.app, actor, "casa", "CAS-3", body.into()).unwrap();
    }

    let report = all(&w);
    let (ana, by_bot, by_helper) = (
        ("ana", [1, 1, 0, 1, 2]),
        ("bot", [3, 0, 1, 0, 1]),
        ("helper", [0, 1, 0, 2, 0]),
    );
    assert_eq!(ranking(&report), [by_bot, ana, by_helper]);
    assert_eq!(counts(|measure| report.totals.of(measure)), [4, 2, 1, 3, 3]);
    let kinds: Vec<&str> = report.authors.iter().map(|row| &*row.author.kind).collect();
    assert_eq!(kinds, ["agent", "user", "agent"]);
    assert_eq!((report.grouping, report.spans.len()), (Grouping::Day, 7));
    let today = report
        .spans
        .iter()
        .fold((0, 0), |sum, day| (sum.0 + day.cards, sum.1 + day.pages));
    assert_eq!(today, (4, 1));

    // Whoever has as many comes by all that they did, and then by name.
    for (sort, first) in [
        (Measure::CardsCreated, [by_bot, ana, by_helper]),
        (Measure::CardsFinished, [ana, by_helper, by_bot]),
        (Measure::PagesCreated, [by_bot, ana, by_helper]),
        (Measure::PageEdits, [by_helper, ana, by_bot]),
        (Measure::Comments, [ana, by_bot, by_helper]),
    ] {
        let report = analytics::report(&w.app, &w.rui, "casa", Period::All, sort).unwrap();
        assert_eq!(ranking(&report), first, "{sort:?}");
    }
}

#[test]
fn a_period_begins_with_its_first_day_and_ends_with_today() {
    let w = World::new();
    for (time, title) in [
        ("2026-03-03T23:59:59.999Z", "a"),
        ("2026-03-04T00:00:00Z", "b"),
        ("2026-03-10T09:00:00Z", "c"),
    ] {
        when(&w, time, || add(&w, &w.ana, title));
    }
    let of = |period: Period, now: &str| {
        let sort = Measure::default();
        analytics::report_at(&w.app, &w.rui, "casa", period, sort, at(now)).unwrap()
    };
    let cards = |period: Period, now: &str| of(period, now).totals.of(Measure::CardsCreated);
    for now in ["2026-03-10T09:00:00Z", "2026-03-10T23:59:59.999Z"] {
        let report = of(Period::Week, now);
        let days: Vec<i64> = report.spans.iter().map(|day| day.cards).collect();
        assert_eq!(days, [1, 0, 0, 0, 0, 0, 1], "{now}");
        assert_eq!(report.spans[0].first, at("2026-03-04T00:00:00Z"));
        assert_eq!(report.totals.of(Measure::CardsCreated), 2);
    }
    assert_eq!(cards(Period::Week, "2026-03-11T00:00:00Z"), 1);
    for (period, last) in [
        (Period::Month, "2026-04-01"),
        (Period::Quarter, "2026-05-31"),
    ] {
        assert_eq!(cards(period, &format!("{last}T12:00:00Z")), 3, "{period:?}");
    }
    assert_eq!(cards(Period::Month, "2026-04-02T12:00:00Z"), 2);
    assert_eq!(cards(Period::Quarter, "2026-06-01T12:00:00Z"), 2);
    let report = of(Period::Month, "2026-06-01T12:00:00Z");
    assert!(report.authors.is_empty() && report.spans.len() == 30);
    assert_eq!(cards(Period::All, "2030-01-01T00:00:00Z"), 3);
}

#[test]
fn a_card_is_finished_once_by_whoever_did_it_first() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member).actor;
    let card = when(&w, "2026-01-10T10:00:00Z", || {
        let card = add(&w, &w.ana, "a");
        put(&w, &bot, &card, "Feito");
        card
    });
    when(&w, "2026-03-09T10:00:00Z", || {
        put(&w, &w.ana, &card, "A fazer");
        put(&w, &w.ana, &card, "Feito");
    });
    assert_eq!(
        ranking(&all(&w)),
        [("ana", [1, 0, 0, 0, 0]), ("bot", [0, 1, 0, 0, 0])]
    );
    // Not again in the period in which it was only finished again.
    let now = at("2026-03-10T00:00:00Z");
    let week = analytics::report_at(
        &w.app,
        &w.rui,
        "casa",
        Period::Week,
        Measure::default(),
        now,
    );
    assert!(week.unwrap().authors.is_empty());
}

#[test]
fn creating_a_page_is_no_edit_and_bringing_back_a_version_is() {
    let w = World::new();
    page(&w, &w.ana, "guide");
    assert_eq!(ranking(&all(&w)), [("ana", [0, 0, 1, 0, 0])]);
    edit(&w, &w.ana, "guide", 1, "Text");
    // Saves no version.
    edit(&w, &w.ana, "guide", 2, "Text");
    wiki::rename(&w.app, &w.ana, "casa", "guide", "manual").unwrap();
    wiki::set_labels(&w.app, &w.ana, "casa", "manual", &["a".into()]).unwrap();
    assert_eq!(ranking(&all(&w)), [("ana", [0, 0, 1, 1, 0])]);
    let how = Restore {
        base_version: 2,
        summary: None,
    };
    wiki::restore(&w.app, &w.ana, "casa", "manual", 1, how).unwrap();
    assert_eq!(ranking(&all(&w)), [("ana", [0, 0, 1, 2, 0])]);
}

#[test]
fn what_was_archived_still_counts() {
    let w = World::new();
    let card = add(&w, &w.ana, "a");
    put(&w, &w.ana, &card, "Feito");
    comments::create(&w.app, &w.ana, "casa", &card, "One".into()).unwrap();
    page(&w, &w.ana, "guide");
    let before = ranking(&all(&w))
        .into_iter()
        .map(|row| row.1)
        .collect::<Vec<_>>();
    assert_eq!(before, [[1, 1, 1, 0, 1]]);
    let archive = |archived| {
        let patch = CardPatch {
            archived: Some(archived),
            ..CardPatch::default()
        };
        cards::update(&w.app, &w.ana, "casa", &card, patch).unwrap();
    };
    archive(true);
    wiki::archive(&w.app, &w.ana, "casa", "guide").unwrap();
    assert_eq!(ranking(&all(&w)), [("ana", before[0])]);
    // Nor is taking a card out of the archive anything new.
    archive(false);
    assert_eq!(ranking(&all(&w)), [("ana", before[0])]);
}

#[test]
fn a_card_was_finished_whatever_its_column_is_called_now() {
    let w = World::new();
    let finished = || all(&w).totals.of(Measure::CardsFinished);
    let rename = |from: &str, to: &str| {
        let patch = ColumnPatch {
            name: Some(to.into()),
            place: None,
        };
        boards::update_column(&w.app, &w.root, "casa", "Board", from, patch).unwrap();
    };
    for title in ["a", "b", "c", "d", "e", "f"] {
        add(&w, &w.ana, title);
    }
    put(&w, &w.ana, "CAS-1", "Feito");
    rename("Feito", "Entregue");
    assert_eq!(finished(), 1);
    put(&w, &w.ana, "CAS-2", "Entregue");
    assert_eq!(finished(), 2);

    // Its first name is another column's from here on, which is for something else.
    column(&w, "Board", "Feito", Kind::Todo);
    put(&w, &w.ana, "CAS-3", "Feito");
    assert_eq!(finished(), 2);

    // One that is gone, after its cards went elsewhere.
    column(&w, "Board", "Publicado", Kind::Done);
    put(&w, &w.ana, "CAS-4", "Publicado");
    put(&w, &w.ana, "CAS-4", "A fazer");
    boards::delete_column(&w.app, &w.root, "casa", "Board", "Publicado").unwrap();
    assert_eq!(finished(), 3);

    // The board's own first one, too, which nothing tells the creation of.
    column(&w, "Board", "Pronto", Kind::Done);
    for card in ["CAS-1", "CAS-2"] {
        put(&w, &w.ana, card, "A fazer");
    }
    boards::delete_column(&w.app, &w.root, "casa", "Board", "Entregue").unwrap();
    assert_eq!(finished(), 3);

    // The same name on two boards at once, for different things: the card's board says which it was.
    boards::create(&w.app, &w.root, "casa", "Outro").unwrap();
    column(&w, "Outro", "Pronto", Kind::Doing);
    let new = NewCard {
        title: "g".into(),
        board: Some("Outro".into()),
        ..NewCard::default()
    };
    let other = cards::create(&w.app, &w.ana, "casa", new).unwrap().key;
    put(&w, &w.ana, &other, "Pronto");
    assert_eq!(finished(), 3);
    put(&w, &w.ana, "CAS-5", "Pronto");
    assert_eq!(finished(), 4);
}

#[test]
fn whoever_reads_the_workspace_sees_it_and_only_its_own() {
    let w = World::new();
    let app = &w.app;
    let read = |actor: &Actor, slug: &str| {
        analytics::report(app, actor, slug, Period::All, Measure::default())
    };
    add(&w, &w.ana, "a");
    members::set(app, &w.root, "loja", "ana", Role::Member).unwrap();
    for title in ["b", "c"] {
        let new = NewCard {
            title: title.into(),
            ..NewCard::default()
        };
        cards::create(app, &w.ana, "loja", new).unwrap();
    }
    let reader = w.agent("casa", "reader", Role::Viewer).actor;
    let stranger = w.agent("loja", "stranger", Role::Admin).actor;
    for actor in [&w.root, &w.ana, &w.rui, &reader] {
        assert_eq!(
            ranking(&read(actor, "casa").unwrap()),
            [("ana", [1, 0, 0, 0, 0])]
        );
    }
    for actor in [&w.ana, &stranger] {
        assert_eq!(
            ranking(&read(actor, "loja").unwrap()),
            [("ana", [2, 0, 0, 0, 0])]
        );
    }
    for actor in [&w.outsider, &stranger] {
        assert_eq!(read(actor, "casa").unwrap_err().code(), "not_found");
    }
    assert_eq!(read(&w.rui, "loja").unwrap_err().code(), "not_found");
}

#[tokio::test]
async fn the_page_has_its_periods_and_orders_in_its_address() {
    let w = World::new();
    let secret = log_in(&w.app, "rui", PASSWORD, "test").unwrap();
    let get = async |path: &str| {
        let request = Request::get(path)
            .header(header::COOKIE, format!("feedme_session={secret}"))
            .header(header::ACCEPT_LANGUAGE, "en");
        let response = w.send(request.body(Body::empty()).unwrap()).await;
        (response.status(), text(response).await)
    };
    let (status, empty) = get("/w/casa/analytics").await;
    assert_eq!(status, StatusCode::OK);
    assert!(empty.contains("Nothing in this period") && !empty.contains("<figure"));
    assert!(empty.contains(" href=\"/w/casa/analytics\" aria-current=\"page\">"));

    let bot = w.agent("casa", "bot", Role::Member);
    add(&w, &bot.actor, "a");
    comments::create(&w.app, &w.ana, "casa", "CAS-1", "One".into()).unwrap();
    let (_, page) = get("/w/casa/analytics").await;
    // Maud writes `&` as `&amp;`.
    for has in [
        "href=\"/w/casa/analytics?days=30&amp;sort=cards_created\" aria-current=\"true\"",
        "href=\"/w/casa/analytics?days=all&amp;sort=cards_created\">All time",
        "aria-sort=\"descending\"><a href=\"/w/casa/analytics?days=30&amp;sort=cards_created&amp;focus=true\">",
        &format!("href=\"/w/casa/activity?actor={}\">bot</a>", bot.id),
        "avatar agent",
        "Day by day",
    ] {
        assert!(page.contains(has), "{has} in {page}");
    }
    assert_eq!(page.matches("aria-sort").count(), 1);
    assert_eq!(page.matches("<figure").count(), 2);

    let place = |page: &str, name: &str| page.find(&format!("\">{name}</a>")).unwrap();
    assert!(place(&page, "bot") < place(&page, "ana"));
    let (_, page) = get("/w/casa/analytics?days=all&sort=comments").await;
    assert!(place(&page, "ana") < place(&page, "bot"));
    assert!(page.contains("href=\"/w/casa/analytics?days=7&amp;sort=comments\">"));
    // Only in an address of a heading that was followed, not in those of the page itself or of a period.
    assert!(!page.contains(" autofocus"));
    let (_, page) = get("/w/casa/analytics?days=30&sort=comments&focus=true").await;
    assert_eq!(page.matches(" autofocus").count(), 1);
    assert!(page.contains("sort=comments&amp;focus=true\" autofocus>Comments</a>"));
    for wrong in ["days=12", "days=x", "sort=name"] {
        let (status, _) = get(&format!("/w/casa/analytics?{wrong}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{wrong}");
    }
}

#[test]
fn moving_between_projects_changes_no_number() {
    let w = World::new();
    let board = |name: &str| boards::create(&w.app, &w.root, "casa", name).unwrap().id;
    let (a, b) = (board("A"), board("B"));
    // The same names, for opposite things: only the board tells which it was.
    column(&w, &a, "Ready", Kind::Done);
    column(&w, &a, "Shipped", Kind::Todo);
    column(&w, &b, "Ready", Kind::Todo);
    column(&w, &b, "Shipped", Kind::Done);
    let on = |title: &str, column: &str| {
        let new = NewCard {
            title: title.into(),
            board: Some(a.clone()),
            column: Some(column.into()),
            ..NewCard::default()
        };
        cards::create(&w.app, &w.ana, "casa", new).unwrap().key
    };
    let finished = on("finished", "A fazer");
    let (open, born_done) = (on("open", "A fazer"), on("born done", "Ready"));
    put(&w, &w.ana, &finished, "Ready");
    put(&w, &w.ana, &open, "Shipped");
    page(&w, &w.ana, "guide");
    let before = all(&w);
    assert_eq!(ranking(&before), [("ana", [3, 1, 1, 0, 0])]);

    let site = NewProject {
        name: "Site".into(),
        ..NewProject::default()
    };
    projects::create(&w.app, &w.root, "casa", site).unwrap();
    let same = |what: &str| {
        let now = all(&w);
        assert_eq!(ranking(&now), ranking(&before), "{what}");
        assert_eq!(now.spans, before.spans, "{what}");
    };
    same("a new project");
    boards::move_to(&w.app, &w.root, "casa", &b, "site", None).unwrap();
    same("a board moved");
    // Each to a column of the same kind, by somebody else.
    for card in [&finished, &open, &born_done] {
        let patch = CardPatch {
            board: Some(b.clone()),
            ..CardPatch::default()
        };
        cards::update(&w.app, &w.root, "casa", card, patch).unwrap();
        same(card);
    }
    wiki::move_to(
        &w.app,
        &w.root,
        "casa",
        "guide",
        wiki::Move {
            project: Some("site".into()),
            ..wiki::Move::default()
        },
    )
    .unwrap();
    same("a page moved");

    // What is finished in a later project counts as it does in the first.
    put(&w, &w.root, &open, "Shipped");
    let now = all(&w);
    assert_eq!(counts(|measure| now.totals.of(measure)), [3, 2, 1, 0, 0]);
}
