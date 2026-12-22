//! Pages linked to cards: who may link, what is recorded, archived ends, the API and both pages.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::Result;
use feedme::page::PageRequest;
use feedme::service::auth::log_in;
use feedme::service::board::cards::{self, Card, CardPatch, Link, NewCard};
use feedme::service::board::claims::{self, ClaimRequest};
use feedme::service::board::pages::{link, unlink};
use feedme::service::events::{self, Event, Filter};
use feedme::service::wiki::{self, NewPage, PageInfo, View};
use feedme::service::{Actor, Role};
use serde_json::json;

fn code<T>(result: Result<T>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(error) => error.code(),
    }
}

fn card(w: &World, ws: &str, title: &str) -> Card {
    let new = NewCard {
        title: title.into(),
        ..NewCard::default()
    };
    cards::create(&w.app, &w.root, ws, new).unwrap()
}

fn page(w: &World, ws: &str, title: &str) -> PageInfo {
    let new = NewPage {
        title: title.into(),
        ..NewPage::default()
    };
    wiki::create(&w.app, &w.root, ws, new).unwrap()
}

fn cards_of(w: &World, page: &str) -> Vec<Link> {
    let found = wiki::get(&w.app, &w.rui, "casa", page, View::Full).unwrap();
    found.cards
}

fn slugs(card: &Card) -> Vec<&str> {
    card.pages.iter().map(|page| page.slug.as_str()).collect()
}

fn events_of(w: &World, subject: &str) -> Vec<Event> {
    let filter = Filter {
        subject_id: Some(subject.into()),
        ..Filter::default()
    };
    let list = events::list(&w.app, &w.rui, "casa", &filter, &PageRequest::default());
    let mut events = list.unwrap().items;
    events.reverse();
    events
}

fn archive_card(w: &World, card: &str) {
    let patch = CardPatch {
        archived: Some(true),
        ..CardPatch::default()
    };
    cards::update(&w.app, &w.ana, "casa", card, patch).unwrap();
}

#[test]
fn members_link_and_viewers_do_not() {
    let w = World::new();
    card(&w, "casa", "Card");
    page(&w, "casa", "Plano");
    let viewer = w.agent("casa", "viewer", Role::Viewer).actor;
    let member = w.agent("casa", "member", Role::Member).actor;
    let stranger = w.agent("loja", "stranger", Role::Admin).actor;
    let attempt = |actor: &Actor| {
        [
            code(link(&w.app, actor, "casa", "CAS-1", "plano")),
            code(unlink(&w.app, actor, "casa", "CAS-1", "plano")),
        ]
    };
    for actor in [&w.rui, &viewer] {
        assert_eq!(attempt(actor), ["forbidden"; 2]);
    }
    for actor in [&w.outsider, &stranger] {
        assert_eq!(attempt(actor), ["not_found"; 2]);
    }
    for actor in [&w.ana, &w.root, &member] {
        assert_eq!(attempt(actor), ["ok"; 2]);
    }
}

#[test]
fn nothing_of_another_workspace_is_linked() {
    let w = World::new();
    let app = &w.app;
    let (ours, our_page) = (card(&w, "casa", "Nosso"), page(&w, "casa", "Nossa"));
    let (theirs, their_page) = (card(&w, "loja", "Deles"), page(&w, "loja", "Delas"));
    // root is in both.
    for page in [&their_page.id, &their_page.slug] {
        assert_eq!(
            code(link(app, &w.root, "casa", &ours.id, page)),
            "not_found"
        );
    }
    for card in [&theirs.id, &theirs.key] {
        let result = link(app, &w.root, "casa", card, &our_page.id);
        assert_eq!(code(result), "not_found");
        let new = NewPage {
            title: "Relatório".into(),
            card: Some(card.clone()),
            ..NewPage::default()
        };
        assert_eq!(code(wiki::create(app, &w.root, "casa", new)), "invalid");
    }
    assert_eq!(w.count("SELECT count(*) FROM card_pages"), 0);
    // The page that could not be linked was not created either.
    assert_eq!(w.count("SELECT count(*) FROM pages"), 2);
}

#[test]
fn links_go_both_ways_and_are_recorded_once() {
    let w = World::new();
    let app = &w.app;
    let (one, two) = (card(&w, "casa", "Um"), card(&w, "casa", "Dois"));
    let (plan, notes) = (page(&w, "casa", "Plano"), page(&w, "casa", "Notas"));

    link(app, &w.ana, "casa", "cas-1", "plano").unwrap();
    link(app, &w.ana, "casa", "CAS-1", &notes.id).unwrap();
    link(app, &w.ana, "casa", "CAS-2", "plano").unwrap();
    let again = link(app, &w.ana, "casa", "CAS-1", "plano").unwrap();
    assert_eq!(slugs(&again), ["plano", "notas"]);
    assert_eq!(again.version, one.version);
    let keys: Vec<String> = cards_of(&w, "plano").into_iter().map(|c| c.key).collect();
    assert_eq!(keys, ["CAS-1", "CAS-2"]);

    let left = unlink(app, &w.ana, "casa", "CAS-1", "plano").unwrap();
    assert_eq!(slugs(&left), ["notas"]);
    let again = unlink(app, &w.ana, "casa", "CAS-1", "plano");
    assert_eq!(code(again), "not_found");
    assert_eq!(cards_of(&w, "plano")[0].id, two.id);

    let events = events_of(&w, &one.id);
    let verbs: Vec<&str> = events.iter().map(|event| event.verb.as_str()).collect();
    assert_eq!(
        verbs,
        ["created", "page_linked", "page_linked", "page_unlinked"]
    );
    let expected = json!({
        "key": "CAS-1", "title": "Um",
        "page": { "id": plan.id, "slug": "plano", "title": "Plano" },
    });
    assert_eq!(events[1].payload, expected);
    assert_eq!(events[3].payload, expected);
}

#[test]
fn a_page_is_born_linked() {
    let w = World::new();
    let one = card(&w, "casa", "Um");
    let new = NewPage {
        title: "Relatório".into(),
        card: Some("CAS-1".into()),
        ..NewPage::default()
    };
    let report = wiki::create(&w.app, &w.ana, "casa", new).unwrap();
    assert_eq!(cards_of(&w, "relatorio")[0].key, "CAS-1");
    // One event for the page and one for the card, whose history tells of its report.
    assert_eq!(events_of(&w, &report.id).len(), 1);
    let last = events_of(&w, &one.id).pop().unwrap();
    assert_eq!(last.verb, "page_linked");
    assert_eq!(last.payload["page"]["title"], "Relatório");
}

#[test]
fn a_claim_does_not_restrict_links() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member).actor;
    card(&w, "casa", "Um");
    page(&w, "casa", "Plano");
    let request = ClaimRequest {
        card: Some("CAS-1".into()),
        ..ClaimRequest::default()
    };
    claims::claim(&w.app, &bot, "casa", request).unwrap();
    link(&w.app, &w.ana, "casa", "CAS-1", "plano").unwrap();
    unlink(&w.app, &w.ana, "casa", "CAS-1", "plano").unwrap();
}

#[test]
fn archived_ends_stay_linked() {
    let w = World::new();
    let app = &w.app;
    card(&w, "casa", "Um");
    card(&w, "casa", "Dois");
    page(&w, "casa", "Plano");
    link(app, &w.ana, "casa", "CAS-1", "plano").unwrap();
    wiki::archive(app, &w.ana, "casa", "plano").unwrap();
    archive_card(&w, "CAS-1");

    let found = cards::get(app, &w.rui, "casa", "CAS-1").unwrap();
    assert!(found.pages[0].archived);
    assert!(cards_of(&w, "plano")[0].archived);
    // An archived page takes no new links, but keeps those it has, or loses them.
    assert_eq!(
        code(link(app, &w.ana, "casa", "CAS-2", "plano")),
        "conflict"
    );
    assert_eq!(code(link(app, &w.ana, "casa", "CAS-1", "plano")), "ok");
    assert_eq!(code(unlink(app, &w.ana, "casa", "CAS-1", "plano")), "ok");
    // An archived card does take them, as it does blockers.
    wiki::unarchive(app, &w.ana, "casa", "plano").unwrap();
    assert_eq!(code(link(app, &w.ana, "casa", "CAS-1", "plano")), "ok");
}

#[tokio::test]
async fn the_api() {
    let w = World::new();
    let token = w.agent("casa", "bot", Role::Member).token;
    let api = |method: &'static str, path: &str, body| {
        let path = format!("/workspaces/casa{path}");
        let (w, token) = (&w, &token);
        async move { w.api(token, method, &path, body).await }
    };
    let one = card(&w, "casa", "Um");
    let new = json!({ "title": "Relatório", "place": "loose", "card": "cas-1" });
    let (status, report) = api("POST", "/pages", Some(new)).await;
    assert_eq!(status, StatusCode::CREATED);
    let plan = page(&w, "casa", "Plano");

    let (status, full) = api("PUT", "/cards/CAS-1/pages/plano", None).await;
    assert_eq!(status, StatusCode::OK);
    let pages = json!([
        { "id": report["id"], "slug": "relatorio", "title": "Relatório" },
        { "id": plan.id, "slug": "plano", "title": "Plano" },
    ]);
    assert_eq!(full["pages"], pages);
    let (_, full) = api("GET", "/cards/CAS-1", None).await;
    assert_eq!(full["pages"], pages);
    for view in ["", "?view=outline"] {
        let (_, found) = api("GET", &format!("/pages/relatorio{view}"), None).await;
        let expected = json!([{ "id": one.id, "key": "CAS-1", "title": "Um", "done": false }]);
        assert_eq!(found["cards"], expected);
    }
    // Lists stay short.
    let (_, list) = api("GET", "/cards", None).await;
    assert_eq!(list["items"][0]["pages"], json!(null));
    let (_, list) = api("GET", "/pages", None).await;
    assert_eq!(list["items"][0]["cards"], json!(null));

    let (status, left) = api("DELETE", "/cards/CAS-1/pages/plano", None).await;
    assert_eq!(
        (status, left["pages"].as_array().unwrap().len()),
        (StatusCode::OK, 1)
    );
    let (status, _) = api("DELETE", "/cards/CAS-1/pages/plano", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let missing = json!({ "title": "Outro", "card": "CAS-99" });
    let (status, answer) = api("POST", "/pages", Some(missing)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(answer["error"]["field"], "card");
}

async fn browse(w: &World, path: &str) -> String {
    let session = log_in(&w.app, "rui", PASSWORD, "test").unwrap();
    let request = Request::builder()
        .uri(path)
        .header(header::COOKIE, format!("feedme_session={session}"))
        .header(header::ACCEPT_LANGUAGE, "pt-BR")
        .body(Body::empty())
        .unwrap();
    let response = w.send(request).await;
    assert_eq!(response.status(), StatusCode::OK, "{path}");
    text(response).await
}

#[tokio::test]
async fn both_pages_show_the_link_and_follow_it() {
    let w = World::new();
    card(&w, "casa", "Um <b>");
    let plan = page(&w, "casa", "Plano <i>");
    let part = format!("/w/casa/pages/{}/cards", plan.id);
    let live = format!("data-live=\"{part}\" data-live-on=\"card\"");
    // Listening before there is anything to show.
    assert!(browse(&w, "/w/casa/pages/plano-i").await.contains(&live));
    assert_eq!(browse(&w, &part).await, "");

    link(&w.app, &w.ana, "casa", "CAS-1", &plan.id).unwrap();
    let to_card = "href=\"/w/casa/cards/CAS-1\">CAS-1 Um &lt;b&gt;</a>";
    let to_page = "href=\"/w/casa/pages/plano-i\">Plano &lt;i&gt;</a>";
    let found = browse(&w, &part).await;
    assert!(found.contains(to_card), "{found}");
    assert!(browse(&w, "/w/casa/pages/plano-i").await.contains(&found));
    for path in ["", "/content"] {
        let html = browse(&w, &format!("/w/casa/cards/CAS-1{path}")).await;
        assert!(html.contains(to_page), "{html}");
    }

    archive_card(&w, "CAS-1");
    wiki::archive(&w.app, &w.ana, "casa", &plan.id).unwrap();
    assert!(browse(&w, &part).await.contains("arquivado"));
    let html = browse(&w, "/w/casa/cards/CAS-1/content").await;
    assert!(html.contains("arquivada"));

    unlink(&w.app, &w.ana, "casa", "CAS-1", &plan.id).unwrap();
    let feed = browse(&w, "/w/casa/activity").await;
    for words in [
        "vinculou a página <a",
        "desvinculou a página <a",
        " de <a",
        " a <a",
    ] {
        assert!(feed.contains(words), "{words} in {feed}");
    }
    assert!(!feed.contains("card: "), "{feed}");
    let history = browse(&w, "/w/casa/cards/CAS-1/history").await;
    assert!(history.contains("</a> ao card") && history.contains("</a> do card"));
}
