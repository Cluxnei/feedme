//! What holds with strangers on the instance: response headers, what people's agents may do, and how much
//! one write can.

mod common;

use axum::body::Body;
use axum::http::{Request, header};
use common::World;
use feedme::service::auth::{self, Credential};
use feedme::service::board::cards::{self, Card, CardFilter, CardPatch, NewCard};
use feedme::service::board::claims::{self, ClaimRequest};
use feedme::service::board::{boards, comments};
use feedme::service::wiki::{self, NewPage};
use feedme::service::{Actor, Role, agents, events, members, search, tokens, workspaces};
use feedme::{App, Config, http};
use serde_json::json;
use tower::ServiceExt;

async fn headers_of(router: axum::Router, uri: &str) -> axum::http::HeaderMap {
    let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
    router.oneshot(request).await.unwrap().headers().clone()
}

#[tokio::test]
async fn responses_carry_the_isolating_headers() {
    let w = World::new();
    let h = headers_of(w.router(), "/healthz").await;
    assert!(
        h[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(h["cross-origin-opener-policy"], "same-origin");
    assert_eq!(h["cross-origin-resource-policy"], "same-origin");
    assert!(h.contains_key("permissions-policy"));
    // Over plain http, as a self-host may run, nothing is promised about https.
    assert!(!h.contains_key(header::STRICT_TRANSPORT_SECURITY));
}

#[tokio::test]
async fn https_is_pinned_only_when_served_over_https() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::open(Config {
        secure_cookies: true,
        ..Config::new(dir.path().join("t.db"))
    })
    .unwrap();
    let h = headers_of(http::router(app), "/healthz").await;
    // This host only, not subdomains: a self-host may share its domain with non-https sites.
    assert_eq!(h[header::STRICT_TRANSPORT_SECURITY], "max-age=63072000");
}

// ---- People, and the agents they answer for ----

fn code<T>(result: feedme::Result<T>) -> &'static str {
    result.err().map_or("ok", |error| error.code())
}

/// Ana, an admin of casa, with an agent that is one too and holds a card.
fn with_anas_agent(w: &World) -> (String, Actor, String) {
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    let agent = agents::create(&w.app, &w.ana, "casa", "bot", Role::Admin).unwrap();
    let token = tokens::create(&w.app, &w.ana, "casa", "bot", "t").unwrap();
    let actor = Actor::agent(agent.id);
    let new = NewCard {
        title: "Work".into(),
        ..NewCard::default()
    };
    let key = cards::create(&w.app, &w.root, "casa", new).unwrap().key;
    let claim = ClaimRequest {
        card: Some(key.clone()),
        ..ClaimRequest::default()
    };
    claims::claim(&w.app, &actor, "casa", claim).unwrap();
    (token.secret, actor, key)
}

#[test]
fn removing_a_person_stops_their_agents() {
    let w = World::new();
    let (token, actor, key) = with_anas_agent(&w);
    let other = w.agent("casa", "other", Role::Member);

    let removed = members::remove(&w.app, &w.root, "casa", "ana").unwrap();
    let removed = serde_json::to_value(removed).unwrap();
    assert_eq!(
        removed,
        json!({ "agents": [{ "name": "bot", "released": [key] }] })
    );
    // Before any token is used below: the first use of one is an event too.
    let events = events::list(
        &w.app,
        &w.root,
        "casa",
        &Default::default(),
        &Default::default(),
    );
    let events = events.unwrap().items;
    assert_eq!(
        (&*events[0].verb, &*events[1].verb),
        ("removed", "released")
    );
    assert_eq!(events[0].payload["agents"], json!(["bot"]));
    let log_in = |token: &str| auth::authenticate(&w.app, &Credential::Token(token.into()));
    assert_eq!(code(log_in(&token)), "unauthenticated");
    assert_eq!(code(log_in(&other.token)), "ok");
    assert_eq!(code(workspaces::get(&w.app, &actor, "casa")), "not_found");
    let card = cards::get(&w.app, &w.root, "casa", &key).unwrap();
    assert!(card.claim.is_none() && card.expired_claim.is_none());

    // Who gives it a new token answers for it from then on.
    let again = tokens::create(&w.app, &w.root, "casa", "bot", "again").unwrap();
    assert_eq!(log_in(&again.secret).unwrap(), actor);
    let agent = agents::get(&w.app, &w.root, "casa", "bot").unwrap();
    assert_eq!(Some(agent.created_by.as_str()), w.root.id());
    assert_eq!(code(workspaces::get(&w.app, &actor, "casa")), "ok");
}

#[test]
fn an_agent_has_no_more_than_its_creators_role() {
    let w = World::new();
    let (_, actor, _) = with_anas_agent(&w);
    let rename = || code(workspaces::rename(&w.app, &actor, "casa", "Nova"));
    assert_eq!(rename(), "ok");
    members::set(&w.app, &w.root, "casa", "ana", Role::Member).unwrap();
    assert_eq!(rename(), "forbidden");
    assert_eq!(
        agents::current(&w.app, &actor).unwrap().unwrap().0.role,
        Role::Member
    );
    members::set(&w.app, &w.root, "casa", "ana", Role::Viewer).unwrap();
    assert_eq!(
        code(boards::create(&w.app, &actor, "casa", "Novo")),
        "forbidden"
    );
    assert_eq!(code(workspaces::get(&w.app, &actor, "casa")), "ok");
}

#[test]
fn only_people_decide_who_is_an_admin() {
    let w = World::new();
    let boss = w.agent("casa", "boss", Role::Admin).actor;
    let set =
        |actor: &Actor, name: &str, role| code(members::set(&w.app, actor, "casa", name, role));
    // The rest of the members are still its business.
    assert_eq!(set(&boss, "rui", Role::Member), "ok");
    assert_eq!(set(&boss, "rui", Role::Admin), "forbidden");
    assert_eq!(set(&w.root, "ana", Role::Admin), "ok");
    assert_eq!(set(&boss, "ana", Role::Member), "forbidden");
    assert_eq!(
        code(members::remove(&w.app, &boss, "casa", "ana")),
        "forbidden"
    );
    assert_eq!(code(members::remove(&w.app, &boss, "casa", "rui")), "ok");
    assert_eq!(set(&Actor::System, "ana", Role::Member), "ok");
}

// ---- What one write may do ----

fn card(w: &World, title: &str, blocked_by: Vec<String>) -> feedme::Result<Card> {
    let new = NewCard {
        title: title.into(),
        blocked_by,
        ..NewCard::default()
    };
    cards::create(&w.app, &w.ana, "casa", new)
}

#[test]
fn a_card_waits_for_a_bounded_number_of_others() {
    let w = World::new();
    let keys: Vec<String> = (0..101)
        .map(|n| card(&w, &format!("c{n}"), Vec::new()).unwrap().key)
        .collect();
    assert_eq!(code(card(&w, "many", keys.clone())), "invalid");
    let full = card(&w, "full", keys[..100].to_vec()).unwrap();
    assert_eq!(full.blocked_by.len(), 100);
    let more = cards::add_blocker(&w.app, &w.ana, "casa", &full.key, &keys[100]);
    assert_eq!(code(more), "conflict");
}

#[test]
fn a_page_links_to_a_bounded_number_of_others() {
    let w = World::new();
    let page = |links: usize| {
        let new = NewPage {
            title: "Links".into(),
            body: (0..links).map(|n| format!("[[p{n}]] ")).collect(),
            ..NewPage::default()
        };
        code(wiki::create(&w.app, &w.ana, "casa", new))
    };
    assert_eq!((page(1000), page(1001)), ("ok", "invalid"));
}

#[test]
fn a_bounded_part_of_the_wiki_is_archived_at_once() {
    let w = World::new();
    let page = |title: String, parent: Option<&str>| {
        let new = NewPage {
            title,
            parent: parent.map(str::to_owned),
            ..NewPage::default()
        };
        wiki::create(&w.app, &w.ana, "casa", new).unwrap().slug
    };
    page("root".into(), None);
    for n in 0..500 {
        page(format!("p{n}"), Some("root"));
    }
    let archive = |page: &str| code(wiki::archive(&w.app, &w.ana, "casa", page));
    assert_eq!(archive("root"), "conflict");
    assert_eq!((archive("p0"), archive("root")), ("ok", "ok"));
    assert_eq!(code(wiki::unarchive(&w.app, &w.ana, "casa", "root")), "ok");
    // The order is as it was, and moving one keeps it.
    let to = wiki::Move {
        place: wiki::Place::Wiki,
        parent: Some("root".into()),
        position: Some(0),
    };
    wiki::move_to(&w.app, &w.ana, "casa", "p499", to).unwrap();
    let tree = wiki::tree(&w.app, &w.ana, "casa").unwrap();
    let slugs: Vec<&str> = tree[0].children.iter().map(|page| &*page.slug).collect();
    assert_eq!(slugs[..3], ["p499", "p1", "p2"]);
    assert_eq!(slugs[498], "p498");
}

#[test]
fn a_comment_is_found_as_its_card() {
    let w = World::new();
    let made = card(&w, "Deploy heron", Vec::new()).unwrap();
    let other = card(&w, "Another", Vec::new()).unwrap();
    let say =
        |text: &str| comments::create(&w.app, &w.ana, "casa", &made.key, text.into()).unwrap();
    let first = say("the heron flies and the ibis too");
    say("ibis again");
    comments::create(&w.app, &w.ana, "casa", &other.key, "nothing".into()).unwrap();
    let find = |query: &str| {
        let found = search::search(
            &w.app,
            &w.rui,
            "casa",
            query,
            Some("card"),
            &Default::default(),
        );
        let hits = found.unwrap().items.into_iter();
        hits.map(|hit| (hit.id, hit.title)).collect::<Vec<_>>()
    };
    let hit = vec![(made.id.clone(), format!("{} Deploy heron", made.key))];
    // Once, however many of its texts match.
    for query in ["heron", "ibis", "flies ibis"] {
        assert_eq!(find(query), hit, "{query}");
    }
    let filter = CardFilter {
        q: Some("ibis".into()),
        ..CardFilter::default()
    };
    let list = cards::list(&w.app, &w.rui, "casa", &filter, &Default::default()).unwrap();
    assert_eq!(list.items.len(), 1);
    comments::edit(
        &w.app,
        &w.ana,
        "casa",
        &made.key,
        &first.id,
        "changed".into(),
    )
    .unwrap();
    assert!(find("flies").is_empty());
    assert_eq!(find("changed"), hit);
}

#[test]
fn a_description_says_who_wrote_it_last() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member).actor;
    let made = card(&w, "Work", Vec::new()).unwrap();
    let by = |card: &Card| card.description_by.clone().unwrap().name;
    assert_eq!(by(&made), "ana");
    let change = |patch| cards::update(&w.app, &bot, "casa", &made.key, patch).unwrap();
    let titled = change(CardPatch {
        title: Some("Other".into()),
        ..CardPatch::default()
    });
    assert_eq!(by(&titled), "ana");
    let described = change(CardPatch {
        description: Some("New".into()),
        ..CardPatch::default()
    });
    assert_eq!(by(&described), "bot");
    assert!(described.description_at >= made.description_at);
}

#[test]
fn the_operator_removes_even_an_admin() {
    let w = World::new();
    with_anas_agent(&w);
    let database = w.dir.path().join("test.db");
    let ran = std::process::Command::new(env!("CARGO_BIN_EXE_feedme"))
        .args([
            "admin",
            "remove-member",
            "--workspace",
            "casa",
            "--username",
            "ana",
        ])
        .env("FEEDME_DB", database)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "removed ana from casa\nrevoked the tokens of the agent bot\n",
        "{ran:?}"
    );
    assert_eq!(code(workspaces::get(&w.app, &w.ana, "casa")), "not_found");
}

/// Before 1.1.0, removing somebody left their agents' tokens as they were.
#[test]
fn an_agent_left_behind_by_an_older_version_stays_stopped() {
    let w = World::new();
    let (old, actor, _) = with_anas_agent(&w);
    let gone =
        "DELETE FROM memberships WHERE user_id = (SELECT id FROM users WHERE username = 'ana')";
    w.raw().execute(gone, []).unwrap();
    let workspaces = || {
        let list = workspaces::list(&w.app, &actor, &Default::default());
        list.unwrap().items.len()
    };
    assert_eq!(workspaces(), 0);
    assert!(agents::current(&w.app, &actor).unwrap().is_none());

    // Whoever takes it over gets it alone: what the one who left may have kept opens nothing.
    let new = tokens::create(&w.app, &w.root, "casa", "bot", "new").unwrap();
    let log_in = |token: &str| auth::authenticate(&w.app, &Credential::Token(token.into()));
    assert_eq!(code(log_in(&old)), "unauthenticated");
    assert_eq!(code(log_in(&new.secret)), "ok");
    assert_eq!(workspaces(), 1);
    // A second token leaves the first one alone.
    tokens::create(&w.app, &w.root, "casa", "bot", "second").unwrap();
    assert_eq!(code(log_in(&new.secret)), "ok");
}
