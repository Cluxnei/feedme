//! Cards mentioned by their keys: what is kept as texts change, the event, older texts, the API and the pages.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::Result;
use feedme::page::PageRequest;
use feedme::service::auth::log_in;
use feedme::service::board::cards::{self, Card, CardPatch, NewCard};
use feedme::service::board::mentions::{self, Mention};
use feedme::service::board::{boards, comments};
use feedme::service::events::{self, Event, Filter};
use feedme::service::wiki::{self, Edit, NewPage, PageInfo, Restore, View};
use feedme::service::{Actor, Role};
use serde_json::json;

fn card(w: &World, ws: &str, title: &str, description: &str) -> Card {
    let new = NewCard {
        title: title.into(),
        description: description.into(),
        ..NewCard::default()
    };
    cards::create(&w.app, &w.root, ws, new).unwrap()
}

fn describe(w: &World, card: &str, description: &str) {
    let patch = CardPatch {
        description: Some(description.into()),
        ..CardPatch::default()
    };
    cards::update(&w.app, &w.ana, "casa", card, patch).unwrap();
}

fn archive(w: &World, card: &str, archived: bool) {
    let patch = CardPatch {
        archived: Some(archived),
        ..CardPatch::default()
    };
    cards::update(&w.app, &w.ana, "casa", card, patch).unwrap();
}

fn page(w: &World, ws: &str, title: &str, body: &str) -> PageInfo {
    let new = NewPage {
        title: title.into(),
        body: body.into(),
        ..NewPage::default()
    };
    wiki::create(&w.app, &w.root, ws, new).unwrap()
}

fn rewrite(w: &World, page: &str, base_version: i64, body: &str) {
    let edit = Edit {
        base_version,
        body: Some(body.into()),
        ..Edit::default()
    };
    wiki::edit(&w.app, &w.ana, "casa", page, edit).unwrap();
}

/// `CAS-2 description comment`, `page guia`: the latest first.
fn mentioned_in(w: &World, card: &str) -> Vec<String> {
    let all = PageRequest::default();
    let list = mentions::of_card(&w.app, &w.rui, "casa", card, &all).unwrap();
    let places = list.items.iter().map(|mention| match mention {
        Mention::Card { card, texts } => format!("{} {}", card.key, texts.join(" ")),
        Mention::Page(page) => format!("page {}", page.slug),
        Mention::Frame { frame, .. } => frame.title.clone(),
    });
    places.collect()
}

fn listed(w: &World, filter: &Filter) -> Vec<Event> {
    let list = events::list(&w.app, &w.rui, "casa", filter, &PageRequest::default());
    list.unwrap().items
}

/// The mentions in a card's history, oldest first.
fn told(w: &World, card: &Card) -> Vec<Event> {
    let filter = Filter {
        subject_id: Some(card.id.clone()),
        ..Filter::default()
    };
    let mut events = listed(w, &filter);
    events.retain(|event| event.verb == "mentioned");
    events.reverse();
    events
}

const NONE: [&str; 0] = [];

#[test]
fn the_table_follows_the_texts() {
    let w = World::new();
    let app = &w.app;
    let one = card(&w, "casa", "Um", "It is CAS-1 itself, before CAS-2");
    let two = card(&w, "casa", "Dois", "After CAS-1, `CAS-3` and UTF-8");
    assert_eq!(mentioned_in(&w, "CAS-1"), ["CAS-2 description"]);
    // The text came before the card.
    assert_eq!(mentioned_in(&w, "CAS-2"), ["CAS-1 description"]);

    let say =
        |card: &str, body: &str| comments::create(app, &w.ana, "casa", card, body.into()).unwrap();
    let comment = say("CAS-2", "As CAS-1 says");
    say("CAS-1", "CAS-1 again");
    assert_eq!(mentioned_in(&w, "CAS-1"), ["CAS-2 description comment"]);
    describe(&w, "CAS-2", "Nothing");
    assert_eq!(mentioned_in(&w, "CAS-1"), ["CAS-2 comment"]);
    comments::edit(app, &w.ana, "casa", "CAS-2", &comment.id, "No".into()).unwrap();
    assert_eq!(mentioned_in(&w, "CAS-1"), NONE);

    let guide = page(&w, "casa", "Guia", "See CAS-1 and CAS-2");
    let cited = || {
        let page = wiki::get(app, &w.rui, "casa", "guia", View::Outline).unwrap();
        assert!(page.cards.is_empty(), "a mention is not a link");
        page.mentions
            .iter()
            .map(|card| card.key.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(cited(), ["CAS-1", "CAS-2"]);
    assert_eq!(mentioned_in(&w, "CAS-1"), ["page guia"]);
    rewrite(&w, "guia", 1, "See CAS-2");
    assert_eq!(mentioned_in(&w, "CAS-1"), NONE);
    assert_eq!(cited(), ["CAS-2"]);
    let how = Restore {
        base_version: 2,
        ..Restore::default()
    };
    wiki::restore(app, &w.ana, "casa", "guia", 1, how).unwrap();
    assert_eq!(mentioned_in(&w, "CAS-1"), ["page guia"]);

    // What is archived does not count, until it comes back.
    wiki::archive(app, &w.ana, "casa", &guide.id).unwrap();
    assert_eq!(mentioned_in(&w, "CAS-1"), NONE);
    wiki::unarchive(app, &w.ana, "casa", &guide.id).unwrap();
    assert_eq!(mentioned_in(&w, "CAS-1"), ["page guia"]);
    assert_eq!(
        mentioned_in(&w, "CAS-2"),
        ["page guia", "CAS-1 description"]
    );
    archive(&w, "CAS-1", true);
    assert_eq!(mentioned_in(&w, "CAS-2"), ["page guia"]);
    archive(&w, "CAS-1", false);
    assert_eq!(
        mentioned_in(&w, "CAS-2"),
        ["page guia", "CAS-1 description"]
    );

    // Being mentioned changes nothing about a card.
    let same = cards::get(app, &w.rui, "casa", "CAS-1").unwrap();
    assert!(same.pages.is_empty() && same.blocked_by.is_empty() && same.blocks.is_empty());
    let first = cards::get(app, &w.rui, "casa", "CAS-2").unwrap();
    describe(&w, "CAS-1", "Now CAS-2 for another reason");
    let after = cards::get(app, &w.rui, "casa", "CAS-2").unwrap();
    assert_eq!(
        (first.version, first.updated_at),
        (after.version, after.updated_at)
    );
    let _ = (one, two);
}

#[test]
fn a_text_that_is_refused_leaves_nothing() {
    let w = World::new();
    card(&w, "casa", "Um", "");
    let missing = NewPage {
        title: "Guia".into(),
        body: "CAS-1".into(),
        card: Some("CAS-9".into()),
        ..NewPage::default()
    };
    wiki::create(&w.app, &w.ana, "casa", missing).unwrap_err();
    assert_eq!(w.count("SELECT count(*) FROM card_mentions"), 0);
    assert_eq!(
        w.count("SELECT count(*) FROM events WHERE verb = 'mentioned'"),
        0
    );
}

#[test]
fn each_text_is_told_of_once() {
    let w = World::new();
    let one = card(&w, "casa", "Um", "");
    let two = card(&w, "casa", "Dois", "After CAS-1. And CAS-1");
    let comment = comments::create(&w.app, &w.ana, "casa", "CAS-2", "CAS-1!".into()).unwrap();
    let guide = page(&w, "casa", "Guia", "CAS-1");
    let expected = [
        (
            &two.id,
            json!({ "kind": "card", "id": two.id, "key": "CAS-2", "title": "Dois" }),
        ),
        (
            &comment.id,
            json!({ "kind": "card", "id": two.id, "key": "CAS-2", "title": "Dois" }),
        ),
        (
            &guide.id,
            json!({ "kind": "page", "id": guide.id, "slug": "guia", "title": "Guia" }),
        ),
    ];
    let events = told(&w, &one);
    assert_eq!(events.len(), 3);
    for (event, (source, place)) in events.iter().zip(expected) {
        let payload = json!({ "key": "CAS-1", "title": "Um", "in": place, "source_id": source });
        assert_eq!(event.payload, payload);
    }

    // Corrected, taken out and put back: nothing new. Another card in it is.
    describe(&w, "CAS-2", "After CAS-1, corrected");
    describe(&w, "CAS-2", "After CAS-3, by mistake");
    describe(&w, "CAS-2", "After CAS-1");
    let edit = |body: &str| {
        comments::edit(&w.app, &w.ana, "casa", "CAS-2", &comment.id, body.into()).unwrap();
    };
    edit("no");
    edit("CAS-1");
    rewrite(&w, "guia", 1, "");
    rewrite(&w, "guia", 2, "CAS-1 and CAS-2");
    assert_eq!(told(&w, &one).len(), 3);
    assert_eq!(told(&w, &two).len(), 1);

    // The feed tells of the texts, and not of what they mention.
    for filter in [
        Filter::default(),
        Filter {
            subject_type: Some("card".into()),
            ..Filter::default()
        },
        Filter {
            actor: w.ana.id().map(Into::into),
            ..Filter::default()
        },
    ] {
        let events = listed(&w, &filter);
        assert!(!events.is_empty() && events.iter().all(|event| event.verb != "mentioned"));
    }
    // Who follows the stream hears of it.
    let stream = events::since(&w.app, &w.rui, "casa", 0, 100).unwrap();
    let heard = stream.iter().filter(|event| event.verb == "mentioned");
    assert_eq!(heard.count(), 4);
}

#[test]
fn keys_from_before_the_prefix_changed_still_work() {
    let w = World::new();
    card(&w, "casa", "Um", "");
    boards::set_card_prefix(&w.app, &w.root, "casa", "LAR").unwrap();
    card(&w, "casa", "Dois", "After CAS-1, before LAR-3. Not LAR-1");
    card(&w, "casa", "Três", "");
    assert_eq!(mentioned_in(&w, "CAS-1"), ["LAR-2 description"]);
    assert_eq!(mentioned_in(&w, "LAR-3"), ["LAR-2 description"]);
}

#[test]
fn workspaces_know_nothing_of_each_other() {
    let w = World::new();
    boards::set_card_prefix(&w.app, &w.root, "loja", "CAS").unwrap();
    let ours = card(&w, "casa", "Nosso", "");
    card(&w, "loja", "Deles", "");
    let second = card(&w, "loja", "Outro", "After CAS-1 and CAS-2");
    page(&w, "loja", "Guia", "CAS-1");
    assert_eq!(mentioned_in(&w, "CAS-1"), NONE);
    assert_eq!(told(&w, &ours).len(), 0);
    assert_eq!(second.key, "CAS-2");
    let resolve = |text| mentions::cited_cards(&w.app, &w.rui, "casa", text).unwrap();
    let found = resolve("CAS-1 CAS-2");
    assert_eq!(found["CAS-1"].title, "Nosso");
    assert!(!found.contains_key("CAS-2"));
    let code = |result: Result<_>| match result {
        Ok(_) => "ok",
        Err(error) => error.code(),
    };
    let of = |actor: &Actor| {
        code(mentions::of_card(&w.app, actor, "loja", "CAS-1", &PageRequest::default()).map(drop))
    };
    assert_eq!((of(&w.rui), of(&w.root)), ("not_found", "ok"));
}

/// Takes the table back to how the migration leaves it.
fn forget(w: &World) {
    for sql in [
        "DELETE FROM card_mentions",
        "INSERT INTO card_mentions_pending SELECT workspace_id FROM meta",
    ] {
        w.execute(sql, ()).unwrap();
    }
}

#[test]
fn older_texts_are_read_after_the_migration() {
    let w = World::new();
    let app = &w.app;
    assert_eq!(w.count("SELECT count(*) FROM card_mentions_pending"), 0);
    card(&w, "casa", "Um", "CAS-1");
    card(&w, "casa", "Dois", "After CAS-1");
    comments::create(app, &w.ana, "casa", "CAS-2", "CAS-1".into()).unwrap();
    page(&w, "casa", "Guia", "CAS-2");
    rewrite(&w, "guia", 1, "CAS-1");
    // More than are written at a time.
    for n in 0..120 {
        comments::create(app, &w.ana, "casa", "CAS-1", format!("CAS-2 {n}")).unwrap();
    }
    page(&w, "loja", "Guia", "LOJ-1 CAS-1");
    // Its description was never changed since that began to be kept.
    let sql = "UPDATE cards SET description_at = NULL WHERE key = 'CAS-2'";
    assert_eq!(w.execute(sql, ()).unwrap(), 1);

    const ALL: &str =
        "SELECT group_concat(project_id || card_key || place_id || source_kind || source_id)
                       FROM card_mentions";
    let rows = || {
        ["casa", "loja"].map(|slug| {
            let raw = w.raw_of(slug);
            raw.query_row(ALL, [], |row| row.get::<_, String>(0))
                .unwrap()
        })
    };
    let (before, events) = (rows(), w.count("SELECT count(*) FROM events"));
    forget(&w);
    // One that is edited before its turn, which is no news either.
    describe(&w, "CAS-2", "Still after CAS-1");
    let edited = w.count("SELECT count(*) FROM events");
    assert_eq!(edited, events + 1);
    mentions::catch_up(app).unwrap();
    assert_eq!(rows(), before);
    assert_eq!(w.count("SELECT count(*) FROM events"), edited);
    assert_eq!(w.count("SELECT count(*) FROM card_mentions_pending"), 0);
    // A server that was stopped before it took the workspace off the list.
    let pending = "INSERT INTO card_mentions_pending SELECT workspace_id FROM meta";
    assert_eq!(w.execute(pending, ()).unwrap(), 2);
    mentions::catch_up(app).unwrap();
    assert_eq!(rows(), before);
}

#[tokio::test]
async fn the_api() {
    let w = World::new();
    let token = w.agent("casa", "bot", Role::Viewer).token;
    let get = |path: String| {
        let (w, token) = (&w, &token);
        async move {
            w.api(token, "GET", &format!("/workspaces/casa{path}"), None)
                .await
        }
    };
    let one = card(&w, "casa", "Um", "");
    let two = card(&w, "casa", "Dois", "CAS-1");
    let guide = page(&w, "casa", "Guia", "CAS-1");
    let mentions = json!([
        { "kind": "page", "id": guide.id, "slug": "guia", "title": "Guia" },
        { "kind": "card", "id": two.id, "key": "CAS-2", "title": "Dois", "done": false,
          "texts": ["description"] },
    ]);
    let (status, list) = get("/cards/cas-1/mentions".into()).await;
    assert_eq!((status, &list["items"]), (StatusCode::OK, &mentions));
    let (_, full) = get("/cards/CAS-1".into()).await;
    assert_eq!(full["mentioned_in"]["items"], mentions);
    let (_, first) = get("/cards/CAS-1/mentions?limit=1".into()).await;
    assert_eq!(first["items"][0], mentions[0]);
    let next = first["next_cursor"].as_str().unwrap();
    let (_, rest) = get(format!("/cards/CAS-1/mentions?limit=1&cursor={next}")).await;
    assert_eq!(
        (&rest["items"][0], &rest["next_cursor"]),
        (&mentions[1], &json!(null))
    );
    let (status, _) = get("/cards/CAS-9/mentions".into()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (_, found) = get("/pages/guia".into()).await;
    let cited = json!([{ "id": one.id, "key": "CAS-1", "title": "Um", "done": false }]);
    assert_eq!((&found["mentions"], &found["cards"]), (&cited, &json!([])));
}

async fn browse(w: &World, path: &str) -> String {
    let session = log_in(&w.app, "rui", PASSWORD, "test").unwrap();
    let request = Request::builder()
        .uri(path)
        .header(header::COOKIE, format!("feedme_session={session}"))
        .body(Body::empty())
        .unwrap();
    let response = w.send(request).await;
    assert_eq!(response.status(), StatusCode::OK, "{path}");
    text(response).await
}

#[tokio::test]
async fn the_pages_link_and_list_them() {
    let w = World::new();
    card(&w, "casa", "Um <b>", "");
    card(&w, "casa", "Dois", "See CAS-1 and CAS-9");
    comments::create(&w.app, &w.ana, "casa", "CAS-2", "CAS-1".into()).unwrap();
    let guide = page(&w, "casa", "Guia", "CAS-1");
    let done = CardPatch {
        column: Some("Feito".into()),
        ..CardPatch::default()
    };
    let link = |class: &str, state: &str| {
        let label = format!("CAS-1 Um &lt;b&gt; — {state}");
        format!(
            r#"<a class="{class}" href="/w/casa/cards/CAS-1" title="{label}" aria-label="{label}""#
        )
    };
    let open = link("cited", "A fazer");
    for (path, times) in [("cards/CAS-2/content", 2), ("pages/guia/content", 1)] {
        let html = browse(&w, &format!("/w/casa/{path}")).await;
        assert_eq!(html.matches(&open).count(), times, "{html}");
        assert!(!html.contains("cards/CAS-9"));
    }
    cards::update(&w.app, &w.ana, "casa", "CAS-1", done).unwrap();
    archive(&w, "CAS-1", true);
    let html = browse(&w, "/w/casa/pages/guia").await;
    assert!(
        html.contains(&link("cited done", "Feito (archived)")),
        "{html}"
    );

    let html = browse(&w, "/w/casa/cards/CAS-1/content").await;
    let (_, section) = html.split_once("Mentioned in").unwrap();
    assert!(
        section.contains(r#"href="/w/casa/cards/CAS-2">CAS-2 Dois</a>"#),
        "{html}"
    );
    assert!(
        section.contains(r#"href="/w/casa/pages/guia">Guia</a>"#),
        "{html}"
    );
    assert_eq!(section.matches("CAS-2 Dois").count(), 1);
    let html = browse(&w, &format!("/w/casa/pages/{}/cards", guide.id)).await;
    assert!(
        html.contains("Mentioned in the text") && !html.contains(">Cards<"),
        "{html}"
    );

    let history = browse(&w, "/w/casa/cards/CAS-1/history").await;
    assert_eq!(
        history.matches("mentioned the card in").count(),
        3,
        "{history}"
    );
    let feed = browse(&w, "/w/casa/activity").await;
    assert!(!feed.contains("mentioned"), "{feed}");
}

/// A large workspace: 10,000 cards and 30,000 mentions, one of them of the same card in most. Run it with
/// `cargo test --release --test mentions -- --ignored --nocapture`.
#[test]
#[ignore = "takes a while, and says how long each thing takes"]
fn a_large_workspace_stays_fast() {
    use std::time::Instant;
    let w = World::new();
    let raw = w.raw_of("casa");
    let author = "INSERT INTO actors (id, kind, name) VALUES ('someone', 'user', 'Someone')";
    raw.execute(author, []).unwrap();
    raw.execute_batch(
        "BEGIN;
         CREATE TEMP TABLE n AS WITH RECURSIVE n (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n LIMIT 10000)
             SELECT n FROM n;
         INSERT INTO cards (id, project_id, key, column_id, position, title, description, labels, priority,
                            created_at, updated_at)
         SELECT printf('01900000-0000-7000-8000-%012d', n), w.workspace_id, 'CAS-' || n,
                (SELECT c.id FROM board_columns c JOIN boards b ON b.id = c.board_id
                 WHERE b.project_id = w.workspace_id ORDER BY c.position LIMIT 1),
                n, 'Card ' || n,
                printf('Goes on from CAS-%d, with what CAS-1 decided.', n % 9999 + 2)
                    || printf('%.*c', 2000, 'x'), '[]', 0, n, n
         FROM n, meta w;
         INSERT INTO card_comments (id, card_id, author_kind, author_id, body, created_at)
         SELECT printf('01900000-0000-7000-9000-%012d', n), printf('01900000-0000-7000-8000-%012d', n),
                'user', 'someone', printf('Like CAS-%d.', (n * 7) % 10000 + 1), n
         FROM n;
         INSERT INTO card_mentions_pending SELECT workspace_id FROM meta;
         UPDATE board_settings SET last_card_number = 10000;
         COMMIT;",
    )
    .unwrap();
    let app = w.app.clone();
    let start = Instant::now();
    let pass = std::thread::spawn(move || {
        mentions::catch_up(&app).unwrap();
        start.elapsed()
    });
    let mut longest = std::time::Duration::ZERO;
    while !pass.is_finished() {
        let start = Instant::now();
        comments::create(&w.app, &w.ana, "casa", "CAS-5", "Meanwhile".into()).unwrap();
        longest = longest.max(start.elapsed());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    println!(
        "all the older texts: {:?}; the longest a comment took meanwhile: {longest:?}",
        pass.join().unwrap()
    );
    println!(
        "mentions: {}",
        w.count("SELECT count(*) FROM card_mentions")
    );

    let time = |what: &str, f: &dyn Fn()| {
        f();
        let start = Instant::now();
        (0..20).for_each(|_| f());
        println!("{what}: {:?}", start.elapsed() / 20);
    };
    let few = PageRequest {
        limit: Some(20),
        cursor: None,
    };
    time("20 mentions of the card that all mention", &|| {
        let list = mentions::of_card(&w.app, &w.rui, "casa", "CAS-1", &few).unwrap();
        assert_eq!(list.items.len(), 20);
    });
    time("the mentions of another card", &|| {
        mentions::of_card(&w.app, &w.rui, "casa", "CAS-500", &few).unwrap();
    });
    let body: String = (1..=1000).map(|n| format!("CAS-{n} ")).collect();
    time("resolving a text with 1000 keys", &|| {
        let found = mentions::cited_cards(&w.app, &w.rui, "casa", &body).unwrap();
        assert_eq!(found.len(), 1000);
    });
    time("a comment without keys", &|| {
        comments::create(&w.app, &w.ana, "casa", "CAS-3", "Fine".into()).unwrap();
    });
    time("a comment with one", &|| {
        comments::create(&w.app, &w.ana, "casa", "CAS-3", "CAS-1".into()).unwrap();
    });
    time("a comment with 1000", &|| {
        comments::create(&w.app, &w.ana, "casa", "CAS-3", body.clone()).unwrap();
    });
}
