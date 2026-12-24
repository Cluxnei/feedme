//! The board: who may do what, claims and their races, dependencies, versions, and its pages.

mod common;

use std::collections::HashSet;
use std::sync::Barrier;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::page::PageRequest;
use feedme::service::attachments;
use feedme::service::auth::log_in;
use feedme::service::board::boards::{self, ColumnPatch, NewColumn, Refusal};
use feedme::service::board::cards::{self, Card, CardFilter, CardPatch, NewCard};
use feedme::service::board::claims::{self, ClaimRequest};
use feedme::service::board::{Kind, Place, Priority, comments};
use feedme::service::events::{self, Event, Filter};
use feedme::service::{Actor, Role, agents, members, search, users, wiki, workspaces};
use feedme::{App, Config, Error, Language, Result};
use serde_json::json;

fn all() -> PageRequest {
    PageRequest::default()
}

fn code<T>(result: Result<T>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(error) => error.code(),
    }
}

fn new(title: &str) -> NewCard {
    NewCard {
        title: title.into(),
        ..NewCard::default()
    }
}

fn add(w: &World, title: &str) -> Card {
    cards::create(&w.app, &w.ana, "casa", new(title)).unwrap()
}

fn move_to(column: &str) -> CardPatch {
    CardPatch {
        column: Some(column.into()),
        ..CardPatch::default()
    }
}

fn update(w: &World, actor: &Actor, card: &str, patch: CardPatch) -> Result<Card> {
    cards::update(&w.app, actor, "casa", card, patch)
}

fn this(card: &str) -> ClaimRequest {
    ClaimRequest {
        card: Some(card.into()),
        ..ClaimRequest::default()
    }
}

fn claim(w: &World, actor: &Actor, request: ClaimRequest) -> Result<Option<Card>> {
    claims::claim(&w.app, actor, "casa", request)
}

fn next(w: &World, actor: &Actor) -> Option<String> {
    claim(w, actor, ClaimRequest::default())
        .unwrap()
        .map(|card| card.key)
}

fn get(w: &World, card: &str) -> Card {
    cards::get(&w.app, &w.ana, "casa", card).unwrap()
}

/// Makes the lease of every claim end a minute ago, as if time had passed.
fn run_out(w: &World) {
    let changed = w.execute(
        "UPDATE card_claims SET expires_at = unixepoch() * 1000 - 60000",
        [],
    );
    assert!(changed.unwrap() > 0);
}

/// The card's events, oldest first.
fn history(w: &World, card: &Card) -> Vec<Event> {
    let filter = Filter {
        subject_id: Some(card.id.clone()),
        ..Filter::default()
    };
    let mut events = events::list(&w.app, &w.ana, "casa", &filter, &all())
        .unwrap()
        .items;
    events.reverse();
    events
}

fn verbs(w: &World, card: &Card) -> Vec<String> {
    history(w, card)
        .into_iter()
        .map(|event| event.verb)
        .collect()
}

fn keys(w: &World, filter: CardFilter) -> Vec<String> {
    let page = cards::list(&w.app, &w.rui, "casa", &filter, &all()).unwrap();
    page.items.into_iter().map(|card| card.key).collect()
}

// ---- Permissions and isolation ----

/// Every operation of the module on `slug`, by name, with its outcome for the actor.
fn attempt(w: &World, actor: &Actor, slug: &str, card: &Card) -> [Vec<&'static str>; 4] {
    let app = &w.app;
    let id = card.id.as_str();
    let column = || NewColumn {
        name: "Revisão".into(),
        kind: Kind::Doing,
        place: None,
    };
    let reads = vec![
        code(boards::list(app, actor, slug, false, &all())),
        code(boards::get(app, actor, slug, None)),
        code(boards::card_prefix(app, actor, slug)),
        code(cards::list(
            app,
            actor,
            slug,
            &CardFilter::default(),
            &all(),
        )),
        code(cards::overview(app, actor, slug, None, 10)),
        code(cards::get(app, actor, slug, id)),
        code(comments::list(app, actor, slug, id, &all())),
    ];
    let layout = vec![
        code(boards::create(app, actor, slug, "Outro")),
        code(boards::rename(app, actor, slug, "Outro", "Mais um")),
        code(boards::create_column(app, actor, slug, "Board", column())),
        code(boards::update_column(
            app,
            actor,
            slug,
            "Board",
            "Revisão",
            ColumnPatch::default(),
        )),
        code(boards::delete_column(app, actor, slug, "Board", "Revisão")),
        code(boards::set_archived(app, actor, slug, "Mais um", true)),
    ];
    let writes = vec![
        code(cards::create(app, actor, slug, new("Card"))),
        code(cards::update(app, actor, slug, id, CardPatch::default())),
        code(comments::create(app, actor, slug, id, "oi".into())),
    ];
    let admin = vec![code(boards::set_card_prefix(app, actor, slug, "FM"))];
    [reads, writes, layout, admin]
}

#[test]
fn each_role_does_what_it_may() {
    let w = World::new();
    let card = add(&w, "Card");
    let all_are = |found: &[&str], expected: &str| {
        assert!(
            found.iter().all(|code| *code == expected),
            "{found:?}, not {expected}"
        );
    };
    let viewer = w.agent("casa", "viewer", Role::Viewer).actor;
    let stranger = w.agent("loja", "stranger", Role::Admin).actor;

    for actor in [&w.rui, &viewer] {
        let [reads, writes, layout, admin] = attempt(&w, actor, "casa", &card);
        all_are(&reads, "ok");
        all_are(&writes, "forbidden");
        all_are(&layout, "forbidden");
        all_are(&admin, "forbidden");
        assert_eq!(code(claim(&w, actor, ClaimRequest::default())), "forbidden");
    }
    for actor in [&w.outsider, &stranger] {
        for outcomes in attempt(&w, actor, "casa", &card) {
            all_are(&outcomes, "not_found");
        }
        assert_eq!(code(claim(&w, actor, ClaimRequest::default())), "not_found");
    }
    // Of the members, only agents change boards and columns.
    let member = w.agent("casa", "member", Role::Member).actor;
    for (actor, expected) in [(&w.ana, "forbidden"), (&member, "ok")] {
        let [reads, writes, layout, admin] = attempt(&w, actor, "casa", &card);
        all_are(&reads, "ok");
        all_are(&writes, "ok");
        all_are(&layout, expected);
        all_are(&admin, "forbidden");
    }
    assert_eq!(
        code(boards::set_card_prefix(&w.app, &w.root, "casa", "fm")),
        "ok"
    );
    // Claims are for agents.
    assert_eq!(
        code(claim(&w, &w.ana, ClaimRequest::default())),
        "forbidden"
    );
}

#[test]
fn nothing_of_another_workspace_can_be_referred_to() {
    let w = World::new();
    let ours = add(&w, "Nosso");
    let theirs = cards::create(&w.app, &w.root, "loja", new("Deles")).unwrap();
    let their_agent = w.agent("loja", "vizinho", Role::Member);
    let their_board = boards::get(&w.app, &w.root, "loja", None).unwrap();
    let app = &w.app;

    assert_eq!(
        code(cards::get(app, &w.root, "casa", &theirs.id)),
        "not_found"
    );
    assert_eq!(
        code(cards::get(app, &w.root, "casa", &theirs.key)),
        "not_found"
    );
    assert_eq!(
        code(cards::add_blocker(
            app, &w.root, "casa", &ours.id, &theirs.id
        )),
        "not_found"
    );
    let to_theirs = move_to(&their_board.columns[0].id);
    assert_eq!(code(update(&w, &w.root, &ours.id, to_theirs)), "not_found");
    let there = NewCard {
        board: Some(their_board.id),
        ..new("x")
    };
    assert_eq!(
        code(cards::create(app, &w.root, "casa", there)),
        "not_found"
    );
    let assigned = NewCard {
        assignee: Some(their_agent.id),
        ..new("x")
    };
    assert_eq!(
        code(cards::create(app, &w.root, "casa", assigned)),
        "invalid"
    );
    assert_eq!(
        code(claim(
            &w,
            &w.agent("casa", "a", Role::Member).actor,
            this(&theirs.id)
        )),
        "not_found"
    );
    assert_eq!(
        next(&w, &w.agent("casa", "b", Role::Member).actor),
        Some("CAS-1".into())
    );
    assert!(
        cards::get(app, &w.root, "loja", &theirs.id)
            .unwrap()
            .claim
            .is_none()
    );
}

// ---- Boards, columns, keys ----

/// What a language's file has for a text, as a name: with a capital.
fn name_in_texts(language: Language, key: &str) -> String {
    let code = language.code();
    let path = format!("{}/texts/{code}.toml", env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::read_to_string(path).unwrap();
    let (_, section) = file.split_once(&format!("\n[{key}]\n")).unwrap();
    let section = section.split("\n[").next().unwrap();
    let start = format!("{code} = \"");
    let mut lines = section.lines();
    let text = lines.find_map(|line| line.strip_prefix(&start)).unwrap();
    let mut letters = text.trim_end_matches('"').chars();
    let first = letters.next().unwrap();
    first.to_uppercase().chain(letters).collect()
}

#[test]
fn new_boards_speak_the_language_of_the_workspace() {
    let w = World::new();
    let real = Language::known().filter(|language| !language.is_made_up());
    let mut seen = 0;
    for language in real {
        let slug = language.code().to_lowercase();
        workspaces::create(&w.app, &w.root, &slug, "Home", language).unwrap();
        let access = workspaces::get(&w.app, &w.root, &slug).unwrap();
        assert_eq!(access.workspace.language, language);
        let mut expected = [
            "shell.board",
            "settings.kind_to_do",
            "settings.kind_in_progress",
            "settings.kind_done",
        ]
        .map(|key| name_in_texts(language, key));
        if language == Language::Portuguese {
            expected[3] = "Feito".into(); // As it was before the others.
        }
        let [first, columns @ ..] = expected;
        boards::create(&w.app, &w.root, &slug, "Second").unwrap();
        for board in [None, Some("Second")] {
            let board = boards::get(&w.app, &w.root, &slug, board).unwrap();
            let found = board.columns.iter().map(|c| (c.name.as_str(), c.kind));
            let kinds = [Kind::Todo, Kind::Doing, Kind::Done];
            assert!(
                found.eq(columns.iter().map(String::as_str).zip(kinds)),
                "{slug}: if its texts changed, service/board/defaults.rs does too: {:?}",
                board.columns
            );
        }
        let boards = boards::list(&w.app, &w.root, &slug, false, &all()).unwrap();
        assert!(
            boards.items.iter().any(|board| board.name == first),
            "{slug}: {first}"
        );
        seen += 1;
    }
    assert_eq!(seen, 19);
    for made_up in Language::known().filter(|language| language.is_made_up()) {
        let refused = workspaces::create(&w.app, &w.root, "fake", "Fake", made_up);
        assert_eq!(code(refused), "invalid");
    }
}

#[test]
fn workspaces_that_existed_get_a_board_in_portuguese() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let old = rusqlite::Connection::open(&path).unwrap();
    old.execute_batch(include_str!("../migrations/0001_foundation.sql"))
        .unwrap();
    old.execute_batch(
        "CREATE TABLE schema_migrations (name TEXT PRIMARY KEY, applied_at INTEGER NOT NULL) STRICT;
         INSERT INTO schema_migrations VALUES ('0001_foundation', 0);
         INSERT INTO workspaces VALUES ('01970000-0000-7000-8000-000000000001', 'casa', 'Casa', 0),
                                       ('01970000-0000-7000-8000-000000000002', '7-a', 'Sete', 0);",
    )
    .unwrap();
    drop(old);
    let app = App::open(Config::new(path)).unwrap();
    workspaces::create(&app, &Actor::System, "nova", "Nova", Language::Portuguese).unwrap();
    let mut ids = HashSet::new();
    for (slug, prefix) in [("casa", "CAS"), ("7-a", "C7A"), ("nova", "NOV")] {
        let board = boards::get(&app, &Actor::System, slug, None).unwrap();
        let columns: Vec<_> = board
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c.kind))
            .collect();
        assert_eq!(
            columns,
            [
                ("A fazer", Kind::Todo),
                ("Em andamento", Kind::Doing),
                ("Feito", Kind::Done)
            ]
        );
        for id in board
            .columns
            .iter()
            .map(|column| &column.id)
            .chain([&board.id])
        {
            assert_eq!(uuid::Uuid::parse_str(id).unwrap().get_version_num(), 7);
            assert!(ids.insert(id.clone()));
        }
        assert_eq!(
            boards::card_prefix(&app, &Actor::System, slug).unwrap(),
            prefix
        );
    }
}

#[test]
fn keys_are_never_reused_and_survive_a_new_prefix() {
    let w = World::new();
    assert_eq!(add(&w, "um").key, "CAS-1");
    // A creation that fails takes no number with it, and one that is archived keeps its own.
    let bad = NewCard {
        labels: vec!["".into()],
        ..new("x")
    };
    assert_eq!(code(cards::create(&w.app, &w.ana, "casa", bad)), "invalid");
    let archive = CardPatch {
        archived: Some(true),
        ..CardPatch::default()
    };
    update(&w, &w.ana, "cas-1", archive).unwrap();
    boards::set_card_prefix(&w.app, &w.root, "casa", "fm").unwrap();
    assert_eq!(add(&w, "dois").key, "FM-2");
    assert_eq!(get(&w, "CAS-1").title, "um");
    assert_eq!(
        code(boards::set_card_prefix(&w.app, &w.root, "casa", "1X")),
        "invalid"
    );
}

#[test]
fn columns_are_reordered_renamed_and_deleted_when_empty() {
    let w = World::new();
    let app = &w.app;
    let names = || {
        let board = boards::get(app, &w.ana, "casa", None).unwrap();
        board
            .columns
            .into_iter()
            .map(|column| column.name)
            .collect::<Vec<_>>()
    };
    let review = NewColumn {
        name: "Revisão".into(),
        kind: Kind::Doing,
        place: Some(Place::Before("Feito".into())),
    };
    boards::create_column(app, &w.root, "casa", "Board", review).unwrap();
    assert_eq!(names(), ["A fazer", "Em andamento", "Revisão", "Feito"]);

    let events = || w.count("SELECT count(*) FROM events WHERE subject_type = 'column'");
    let place = |column: &str, place| {
        let patch = ColumnPatch {
            name: None,
            place: Some(place),
        };
        boards::update_column(app, &w.root, "casa", "Board", column, patch).unwrap();
    };
    place("Feito", Place::Top);
    assert_eq!(names(), ["Feito", "A fazer", "Em andamento", "Revisão"]);
    place("Feito", Place::After("Em andamento".into()));
    assert_eq!(names(), ["A fazer", "Em andamento", "Feito", "Revisão"]);
    // Where it is already: nothing happens, and nothing is recorded.
    let before = events();
    place("Feito", Place::After("Em andamento".into()));
    place("Feito", Place::Before("Revisão".into()));
    place("Feito", Place::Before("Feito".into()));
    place("A fazer", Place::Top);
    place("Revisão", Place::Bottom);
    assert_eq!(events(), before);

    let rename = |to: &str| {
        let patch = ColumnPatch {
            name: Some(to.into()),
            place: None,
        };
        boards::update_column(app, &w.root, "casa", "Board", "Revisão", patch)
    };
    assert_eq!(code(rename("feito")), "conflict");
    rename("Em revisão").unwrap();

    let card = add(&w, "Card");
    update(&w, &w.ana, &card.key, move_to("Em revisão")).unwrap();
    let delete = |column: &str| boards::delete_column(app, &w.root, "casa", "Board", column);
    assert_eq!(code(delete("Em revisão")), "conflict");
    update(&w, &w.ana, &card.key, move_to("A fazer")).unwrap();
    delete("Em revisão").unwrap();
    // Empty, but the last of its kind.
    assert_eq!(code(delete("Em andamento")), "conflict");
}

// ---- Cards ----

#[test]
fn an_archived_board_keeps_its_cards_out_of_the_way() {
    let w = World::new();
    let app = &w.app;
    let bot = w.agent("casa", "bot", Role::Member).actor;
    let archive = |board: &str, archived| boards::set_archived(app, &bot, "casa", board, archived);
    let refusal = |result: Result<boards::Board>| match result {
        Err(Error::Board(refusal)) => refusal,
        other => panic!("{other:?}"),
    };
    let names = |archived| {
        let list = boards::list(app, &w.rui, "casa", archived, &all()).unwrap();
        let names = list.items.into_iter().map(|board| board.name);
        names.collect::<Vec<_>>()
    };
    assert_eq!(refusal(archive("Board", true)), Refusal::OnlyBoard);

    let other = boards::create(app, &bot, "casa", "Outro").unwrap();
    let there = NewCard {
        board: Some("Outro".into()),
        ..new("there")
    };
    let there = cards::create(app, &bot, "casa", there).unwrap().key;
    let here = add(&w, "here").key;
    claim(&w, &bot, this(&there)).unwrap();
    assert_eq!(
        refusal(archive("Outro", true)),
        Refusal::CardsClaimed(vec![there.clone()])
    );
    claims::release(app, &bot, "casa", &there).unwrap();

    let before = w.count("SELECT count(*) FROM events");
    assert!(archive("Outro", true).unwrap().archived_at.is_some());
    archive("Outro", true).unwrap();
    assert_eq!(w.count("SELECT count(*) FROM events"), before + 1);
    assert_eq!(
        (names(false), names(true)),
        (vec!["Board".into()], vec!["Outro".into()])
    );

    // Its card can be read, but is not listed, ready, claimed, or joined by others.
    assert!(!get(&w, &there).ready);
    assert_eq!(keys(&w, CardFilter::default()), [here.as_str()]);
    let on = |board: &str| CardFilter {
        board: Some(board.into()),
        ..CardFilter::default()
    };
    assert_eq!(keys(&w, on("Outro")), [there.as_str()]);
    let in_column = CardFilter {
        column: Some(other.columns[0].id.clone()),
        ..CardFilter::default()
    };
    assert_eq!(keys(&w, in_column), [there.as_str()]);
    assert_eq!(cards::count_available(app, &bot, "casa").unwrap(), 1);
    assert_eq!(code(claim(&w, &bot, this(&there))), "conflict");
    let column = &other.columns[0].id;
    let into = |board: Option<&str>, column: Option<&str>| {
        let new = NewCard {
            board: board.map(Into::into),
            column: column.map(Into::into),
            ..new("no")
        };
        code(cards::create(app, &bot, "casa", new))
    };
    assert_eq!(into(Some("Outro"), None), "conflict");
    assert_eq!(into(None, Some(column)), "conflict");
    assert_eq!(code(update(&w, &bot, &here, move_to(column))), "conflict");
    assert_eq!(
        code(boards::rename(app, &bot, "casa", "Outro", "x")),
        "conflict"
    );
    let gone = boards::delete_column(app, &bot, "casa", "Outro", column);
    assert_eq!(code(gone), "conflict");
    // Its name stays taken, and its cards can leave.
    assert_eq!(code(boards::create(app, &bot, "casa", "outro")), "conflict");
    let todo = boards::get(app, &bot, "casa", None).unwrap().columns[0]
        .id
        .clone();
    assert!(update(&w, &bot, &there, move_to(&todo)).unwrap().ready);

    archive("Outro", false).unwrap();
    assert_eq!(names(false), ["Board", "Outro"]);
    assert_eq!(into(Some("Outro"), None), "ok");
}

#[test]
fn cards_are_ordered_filtered_and_paged() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    for title in ["um", "dois", "três"] {
        add(&w, title);
    }
    let fourth = NewCard {
        title: "Publicação".into(),
        description: "Enviar a imagem".into(),
        labels: vec!["Infra".into(), "infra ".into()],
        assignee: Some("bot".into()),
        place: Some(Place::After("CAS-1".into())),
        blocked_by: vec!["CAS-2".into()],
        ..NewCard::default()
    };
    let fourth = cards::create(&w.app, &w.ana, "casa", fourth).unwrap();
    assert_eq!(fourth.labels, ["infra"]);
    let filter = CardFilter::default;
    assert_eq!(keys(&w, filter()), ["CAS-1", "CAS-4", "CAS-2", "CAS-3"]);

    let place = |card: &str, place| {
        let patch = CardPatch {
            place: Some(place),
            ..CardPatch::default()
        };
        update(&w, &w.ana, card, patch).unwrap()
    };
    // The place is not something that a stale version could overwrite.
    assert_eq!(place("CAS-3", Place::Top).version, 1);
    place("CAS-1", Place::Before("CAS-2".into()));
    assert_eq!(keys(&w, filter()), ["CAS-3", "CAS-4", "CAS-1", "CAS-2"]);
    let events = w.count("SELECT count(*) FROM events");
    place("CAS-1", Place::Before("CAS-2".into()));
    update(
        &w,
        &w.ana,
        "CAS-1",
        CardPatch {
            title: Some("um".into()),
            ..CardPatch::default()
        },
    )
    .unwrap();
    assert_eq!(w.count("SELECT count(*) FROM events"), events);

    update(&w, &w.ana, "CAS-3", move_to("feito")).unwrap();
    let one = |name: &str| Some(name.to_owned());
    for (filter, expected) in [
        (
            CardFilter {
                column: one("Feito"),
                ..filter()
            },
            vec!["CAS-3"],
        ),
        (
            CardFilter {
                kind: Some(Kind::Todo),
                ..filter()
            },
            vec!["CAS-4", "CAS-1", "CAS-2"],
        ),
        (
            CardFilter {
                label: one("INFRA"),
                ..filter()
            },
            vec!["CAS-4"],
        ),
        (
            CardFilter {
                assignee: one("bot"),
                ..filter()
            },
            vec!["CAS-4"],
        ),
        (
            CardFilter {
                assignee: one(&bot.id),
                ..filter()
            },
            vec!["CAS-4"],
        ),
        (
            CardFilter {
                ready: Some(true),
                ..filter()
            },
            vec!["CAS-1", "CAS-2"],
        ),
        (
            CardFilter {
                ready: Some(false),
                ..filter()
            },
            vec!["CAS-4", "CAS-3"],
        ),
        (
            CardFilter {
                claimed: Some(true),
                ..filter()
            },
            vec![],
        ),
        (
            CardFilter {
                q: one("publicacao ima"),
                ..filter()
            },
            vec!["CAS-4"],
        ),
        (
            CardFilter {
                q: one("cas-2"),
                ..filter()
            },
            vec!["CAS-2"],
        ),
        (
            CardFilter {
                q: one("--"),
                ..filter()
            },
            vec![],
        ),
        (
            CardFilter {
                archived: true,
                ..filter()
            },
            vec![],
        ),
    ] {
        assert_eq!(keys(&w, filter.clone()), expected, "{filter:?}");
    }
    w.execute(
        "UPDATE users SET display_name = 'Ana Lima' WHERE username = 'ana'",
        [],
    )
    .unwrap();
    for name in ["ana", "Ana Lima"] {
        let patch = CardPatch {
            assignee: Some(Some(name.into())),
            ..CardPatch::default()
        };
        update(&w, &w.ana, "CAS-1", patch).unwrap();
        assert_eq!(
            keys(
                &w,
                CardFilter {
                    assignee: one(name),
                    ..filter()
                }
            ),
            ["CAS-1"]
        );
    }
    let typo = CardFilter {
        column: one("Feitos"),
        ..filter()
    };
    assert_eq!(
        code(cards::list(&w.app, &w.ana, "casa", &typo, &all())),
        "not_found"
    );

    let (mut cursor, mut seen) = (None, Vec::new());
    loop {
        let request = PageRequest {
            limit: Some(1),
            cursor,
        };
        let page = cards::list(&w.app, &w.ana, "casa", &filter(), &request).unwrap();
        seen.extend(page.items.into_iter().map(|card| card.key));
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(seen, ["CAS-4", "CAS-1", "CAS-2", "CAS-3"]);
}

/// A listing is found column by column, or from what is searched or claimed: with any filter, pages that
/// end anywhere add up to the whole, in the order of the board.
#[test]
fn pages_of_any_listing_add_up_to_the_whole() {
    let w = World::new();
    boards::create(&w.app, &w.root, "casa", "Second").unwrap();
    let bot = w.agent("casa", "bot", Role::Member);
    let mut made = Vec::new();
    for n in 0..24 {
        let card = NewCard {
            board: Some(if n % 3 == 0 { "Second" } else { "Board" }.into()),
            column: Some(["A fazer", "Em andamento", "Feito"][n % 4 % 3].into()),
            labels: vec![["even", "odd"][n % 2].into()],
            description: "um texto com arroz".into(),
            ..new(&format!("Card {n}"))
        };
        made.push(cards::create(&w.app, &w.ana, "casa", card).unwrap());
    }
    for card in made.iter().filter(|card| card.ready).take(5) {
        claim(&w, &bot.actor, this(&card.key)).unwrap();
    }
    let archive = CardPatch {
        archived: Some(true),
        ..CardPatch::default()
    };
    update(&w, &w.ana, &made[9].key, archive).unwrap();
    let any = CardFilter::default;
    let filters = [
        (any(), 23),
        (
            CardFilter {
                archived: true,
                ..any()
            },
            1,
        ),
        (
            CardFilter {
                board: Some("Second".into()),
                ..any()
            },
            7,
        ),
        (
            CardFilter {
                label: Some("odd".into()),
                ..any()
            },
            11,
        ),
        (
            CardFilter {
                claimed: Some(true),
                ..any()
            },
            5,
        ),
        (
            CardFilter {
                claimed: Some(false),
                ..any()
            },
            18,
        ),
        (
            CardFilter {
                q: Some("arroz".into()),
                ..any()
            },
            23,
        ),
        (
            CardFilter {
                q: Some("arroz".into()),
                claimed: Some(true),
                ..any()
            },
            5,
        ),
        (
            CardFilter {
                q: Some("feijao".into()),
                ..any()
            },
            0,
        ),
    ];
    let held = cards::held(&w.app, &bot.actor, "casa").unwrap();
    let claimed = CardFilter {
        claimed: Some(true),
        ..any()
    };
    let held: Vec<_> = held.into_iter().map(|card| card.key).collect();
    assert_eq!(held, keys(&w, claimed));
    let other = w.agent("casa", "other", Role::Member);
    assert!(
        cards::held(&w.app, &other.actor, "casa")
            .unwrap()
            .is_empty()
    );
    for (filter, count) in filters {
        let whole = keys(&w, filter.clone());
        assert_eq!(whole.len(), count, "{filter:?}");
        for limit in [1, 4, 5] {
            let mut request = PageRequest {
                limit: Some(limit),
                cursor: None,
            };
            let mut paged = Vec::new();
            loop {
                let page = cards::list(&w.app, &w.rui, "casa", &filter, &request).unwrap();
                paged.extend(page.items.into_iter().map(|card| card.key));
                request.cursor = page.next_cursor;
                if request.cursor.is_none() {
                    break;
                }
            }
            assert_eq!(paged, whole, "{limit} at a time, {filter:?}");
        }
    }
}

#[test]
fn a_stale_version_is_refused() {
    let w = World::new();
    let card = add(&w, "Card");
    let edit = |version, title: &str| {
        let patch = CardPatch {
            version,
            title: Some(title.into()),
            ..CardPatch::default()
        };
        update(&w, &w.ana, &card.key, patch)
    };
    let changed = edit(Some(card.version), "Primeiro").unwrap();
    assert_eq!(changed.version, card.version + 1);
    assert_eq!(code(edit(Some(card.version), "Segundo")), "conflict");
    assert_eq!(get(&w, &card.key).title, "Primeiro");
    comments::create(&w.app, &w.ana, "casa", &card.key, "oi".into()).unwrap();
    assert_eq!(code(edit(Some(changed.version), "Terceiro")), "ok");
    assert_eq!(code(edit(None, "Quarto")), "ok");
}

#[test]
fn each_change_is_an_event_that_reads_alone() {
    let w = World::new();
    let card = add(&w, "Card");
    let patch = CardPatch {
        title: Some("Outro".into()),
        priority: Some(Priority::High),
        assignee: Some(Some("ana".into())),
        column: Some("Em andamento".into()),
        ..CardPatch::default()
    };
    update(&w, &w.ana, &card.key, patch).unwrap();
    add(&w, "Base");
    cards::add_blocker(&w.app, &w.ana, "casa", &card.key, "CAS-2").unwrap();
    cards::remove_blocker(&w.app, &w.ana, "casa", &card.key, "CAS-2").unwrap();
    for archived in [true, false] {
        let patch = CardPatch {
            archived: Some(archived),
            ..CardPatch::default()
        };
        update(&w, &w.ana, &card.key, patch).unwrap();
    }
    let comment = comments::create(&w.app, &w.ana, "casa", &card.key, "oi".into()).unwrap();
    comments::edit(&w.app, &w.ana, "casa", &card.key, &comment.id, "olá".into()).unwrap();
    assert_eq!(
        verbs(&w, &card),
        [
            "created",
            "updated",
            "moved",
            "blocked",
            "unblocked",
            "archived",
            "restored",
            "commented",
            "comment_edited"
        ]
    );
    let events = history(&w, &card);
    let changes = &events[1].payload["changes"];
    assert_eq!(changes["title"], json!({ "from": "Card", "to": "Outro" }));
    assert_eq!(changes["priority"], json!({ "from": "none", "to": "high" }));
    assert_eq!(changes["assignee"], json!({ "from": null, "to": "ana" }));
    assert_eq!(events[2].payload["to"], "Em andamento");
    assert_eq!(events[3].payload["blocker"]["key"], "CAS-2");
}

#[test]
fn an_unchanged_assignee_may_be_gone() {
    let w = World::new();
    let app = &w.app;
    w.agent("casa", "bot", Role::Member);
    users::create(
        app,
        &Actor::System,
        users::NewUser {
            username: "bia".into(),
            display_name: Some("Bia Reis".into()),
            password: PASSWORD.into(),
            is_admin: false,
        },
    )
    .unwrap();
    members::set(app, &w.root, "casa", "bia", Role::Member).unwrap();
    let assign = |to: &str| CardPatch {
        assignee: Some(Some(to.into())),
        ..CardPatch::default()
    };
    let cards = ["bot", "bia"].map(|name| {
        let key = add(&w, "Card").key;
        update(&w, &w.ana, &key, assign(name)).unwrap()
    });
    agents::deactivate(app, &w.root, "casa", "bot").unwrap();
    members::remove(app, &w.root, "casa", "bia").unwrap();

    for (card, names) in cards.iter().zip([vec!["bot"], vec!["bia", "Bia Reis"]]) {
        let id = card.assignee.as_ref().unwrap().id.as_str();
        for name in names.into_iter().chain([id]) {
            let patch = CardPatch {
                title: Some(format!("Com {name}")),
                ..assign(name)
            };
            let updated = update(&w, &w.ana, &card.key, patch).unwrap();
            assert_eq!(updated.assignee, card.assignee);
            let last = history(&w, card).pop().unwrap();
            assert_eq!(last.payload["changes"]["assignee"], json!(null));
        }
    }
    // Neither can be given another card.
    assert_eq!(code(update(&w, &w.ana, "CAS-1", assign("bia"))), "invalid");
    assert_eq!(code(update(&w, &w.ana, "CAS-2", assign("bot"))), "invalid");
}

#[test]
fn comments_belong_to_their_author() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member).actor;
    let card = add(&w, "Card");
    let comment = comments::create(&w.app, &bot, "casa", &card.key, "palavra rara".into()).unwrap();
    let edit = |actor: &Actor, body: &str| {
        comments::edit(&w.app, actor, "casa", &card.key, &comment.id, body.into())
    };
    for actor in [&w.root, &w.ana] {
        assert_eq!(code(edit(actor, "x")), "forbidden");
    }
    assert_eq!(code(edit(&bot, "  ")), "invalid");
    let found = |word: &str| {
        search::search(&w.app, &w.rui, "casa", word, None, &all())
            .unwrap()
            .items
            .len()
    };
    assert_eq!(found("rara"), 1);
    assert!(edit(&bot, "outra").unwrap().edited_at.is_some());
    assert_eq!((found("rara"), found("outra")), (0, 1));
}

// ---- Dependencies ----

#[test]
fn blockers_decide_readiness_and_make_no_cycle() {
    let w = World::new();
    let app = &w.app;
    for title in ["a", "b", "c"] {
        add(&w, title);
    }
    let block = |card: &str, by: &str| cards::add_blocker(app, &w.ana, "casa", card, by);
    block("CAS-1", "CAS-2").unwrap();
    block("CAS-2", "CAS-3").unwrap();
    assert_eq!(code(block("CAS-3", "CAS-1")), "conflict");
    assert_eq!(code(block("CAS-2", "CAS-1")), "conflict");
    assert_eq!(code(block("CAS-1", "CAS-1")), "conflict");
    // Two ways to the same card are not a cycle.
    block("CAS-1", "CAS-3").unwrap();
    assert_eq!(w.count("SELECT count(*) FROM card_dependencies"), 3);

    let ready = |key| get(&w, key).ready;
    assert_eq!(
        (ready("CAS-1"), ready("CAS-2"), ready("CAS-3")),
        (false, false, true)
    );
    update(&w, &w.ana, "CAS-3", move_to("Feito")).unwrap();
    assert_eq!(
        (ready("CAS-1"), ready("CAS-2"), ready("CAS-3")),
        (false, true, false)
    );
    update(&w, &w.ana, "CAS-2", move_to("Feito")).unwrap();
    assert!(ready("CAS-1"));
    let bot = w.agent("casa", "bot", Role::Member).actor;
    update(&w, &w.ana, "CAS-2", move_to("A fazer")).unwrap();
    assert_eq!(code(claim(&w, &bot, this("CAS-1"))), "conflict");
}

// ---- Claims ----

#[test]
fn concurrent_claims_never_hand_out_a_card_twice() {
    const AGENTS: usize = 16;
    const CARDS: usize = 40;
    let w = World::new();
    for n in 0..CARDS {
        add(&w, &format!("Card {n}"));
    }
    let agents: Vec<Actor> = (0..AGENTS)
        .map(|n| w.agent("casa", &format!("bot-{n}"), Role::Member).actor)
        .collect();
    // Half of them through a second App on the same file, as another process would.
    let other = App::open(Config::new(w.dir.path().join("test.db"))).unwrap();
    let start = Barrier::new(AGENTS);
    let taken: Vec<(String, String)> = std::thread::scope(|scope| {
        let workers: Vec<_> = agents
            .iter()
            .enumerate()
            .map(|(n, agent)| {
                let app = if n % 2 == 0 { &w.app } else { &other };
                let start = &start;
                scope.spawn(move || {
                    let mut mine = Vec::new();
                    start.wait();
                    while let Some(card) =
                        claims::claim(app, agent, "casa", ClaimRequest::default()).unwrap()
                    {
                        assert_eq!(Some(card.claim.unwrap().agent.id.as_str()), agent.id());
                        mine.push((card.key, agent.id().unwrap().to_owned()));
                    }
                    mine
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect()
    });
    assert_eq!(taken.len(), CARDS);
    let distinct: HashSet<&String> = taken.iter().map(|(key, _)| key).collect();
    assert_eq!(distinct.len(), CARDS);
    for (key, agent) in &taken {
        assert_eq!(&get(&w, key).claim.unwrap().agent.id, agent);
    }
    assert_eq!(
        w.count("SELECT count(*) FROM events WHERE verb = 'claimed'"),
        CARDS as i64
    );
}

#[test]
fn one_agent_wins_a_given_card() {
    let w = World::new();
    add(&w, "Card");
    let agents: Vec<Actor> = (0..12)
        .map(|n| w.agent("casa", &format!("bot-{n}"), Role::Member).actor)
        .collect();
    let start = Barrier::new(agents.len());
    let won = std::thread::scope(|scope| {
        let attempts: Vec<_> = agents
            .iter()
            .map(|agent| {
                scope.spawn(|| {
                    start.wait();
                    code(claim(&w, agent, this("CAS-1")))
                })
            })
            .collect();
        let outcomes = attempts.into_iter().map(|attempt| attempt.join().unwrap());
        outcomes.filter(|outcome| *outcome == "ok").count()
    });
    assert_eq!(won, 1);
}

#[test]
fn the_next_card_goes_by_priority_then_position() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    let gone = w.agent("casa", "gone", Role::Member);
    let card = |title: &str, priority, label: &str, assignee: Option<&str>| {
        let new = NewCard {
            title: title.into(),
            priority,
            labels: vec![label.into()],
            assignee: assignee.map(Into::into),
            ..NewCard::default()
        };
        cards::create(&w.app, &w.ana, "casa", new).unwrap()
    };
    card("1 low", Priority::Low, "x", None);
    card("2 high", Priority::High, "x", None);
    card("3 high, first", Priority::High, "x", None);
    card("4 ana's", Priority::Urgent, "x", Some("ana"));
    card("5 blocked", Priority::Urgent, "x", None);
    card("6 mine", Priority::Medium, "x", Some("bot"));
    card(
        "7 of an agent that is gone",
        Priority::Medium,
        "x",
        Some("gone"),
    );
    card("8 other label", Priority::Urgent, "Docs", None);
    cards::add_blocker(&w.app, &w.ana, "casa", "CAS-5", "CAS-1").unwrap();
    agents::deactivate(&w.app, &w.root, "casa", &gone.id).unwrap();
    let first = CardPatch {
        place: Some(Place::Top),
        ..CardPatch::default()
    };
    update(&w, &w.ana, "CAS-3", first).unwrap();

    let labelled = ClaimRequest {
        label: Some("docs".into()),
        ..ClaimRequest::default()
    };
    let taken = claim(&w, &bot.actor, labelled).unwrap().unwrap();
    assert_eq!(
        (taken.key.as_str(), taken.column.kind),
        ("CAS-8", Kind::Doing)
    );
    let order: Vec<String> = std::iter::from_fn(|| next(&w, &bot.actor)).collect();
    assert_eq!(order, ["CAS-3", "CAS-2", "CAS-6", "CAS-7", "CAS-1"]);
    // Asked for by name, a card assigned to somebody else is still given.
    assert_eq!(code(claim(&w, &bot.actor, this("CAS-4"))), "ok");
}

#[test]
fn a_deactivated_agent_lets_go_of_its_cards() {
    let w = World::new();
    let gone = w.agent("casa", "gone", Role::Member);
    let bot = w.agent("casa", "bot", Role::Member);
    let card = add(&w, "Login");
    claim(&w, &gone.actor, this(&card.key)).unwrap();
    agents::deactivate(&w.app, &w.root, "casa", "gone").unwrap();
    assert!(get(&w, &card.key).claim.is_none());
    assert_eq!(verbs(&w, &card).last().unwrap(), "released");
    assert_eq!(next(&w, &bot.actor), Some(card.key));
}

/// A viewer could neither complete nor release what it holds.
#[test]
fn an_agent_that_becomes_a_viewer_lets_go_of_its_cards() {
    let w = World::new();
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    let agent = |name: &str, role| {
        let agent = agents::create(&w.app, &w.ana, "casa", name, role).unwrap();
        Actor::agent(agent.id)
    };
    let (boss, bot) = (agent("boss", Role::Admin), agent("bot", Role::Member));
    let other = w.agent("casa", "other", Role::Member);
    let cards = ["One", "Two", "Three"].map(|title| add(&w, title));
    for (actor, card) in [&boss, &bot, &other.actor].into_iter().zip(&cards) {
        claim(&w, actor, this(&card.key)).unwrap();
    }
    let holds = || {
        cards
            .each_ref()
            .map(|card| get(&w, &card.key).claim.is_some())
    };
    let released = |card: &Card, by: &str| {
        let events = history(&w, card);
        let last = events.last().unwrap();
        assert_eq!(
            (last.verb.as_str(), last.actor.name.as_str()),
            ("released", by)
        );
    };

    // Less than before, and still enough to work.
    agents::set_role(&w.app, &w.root, "casa", "boss", Role::Member).unwrap();
    members::set(&w.app, &w.root, "casa", "ana", Role::Member).unwrap();
    assert_eq!(holds(), [true, true, true]);

    agents::set_role(&w.app, &w.root, "casa", "boss", Role::Viewer).unwrap();
    assert_eq!(holds(), [false, true, true]);
    released(&cards[0], "root");
    // Those of a person who becomes one can do no more than they.
    members::set(&w.app, &w.root, "casa", "ana", Role::Viewer).unwrap();
    assert_eq!(holds(), [false, false, true]);
    released(&cards[1], "root");
    assert_eq!(next(&w, &other.actor), Some(cards[0].key.clone()));
}

#[test]
fn a_card_of_an_agent_whose_person_left_is_for_anyone() {
    let w = World::new();
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    agents::create(&w.app, &w.ana, "casa", "anas", Role::Member).unwrap();
    let bot = w.agent("casa", "bot", Role::Member);
    let card = NewCard {
        assignee: Some("anas".into()),
        ..new("Login")
    };
    let card = cards::create(&w.app, &w.root, "casa", card).unwrap();
    // It is hers while she is there, and may be given a token.
    assert_eq!(next(&w, &bot.actor), None);
    members::remove(&w.app, &w.root, "casa", "ana").unwrap();
    let ready = cards::count_available(&w.app, &bot.actor, "casa").unwrap();
    assert_eq!((ready, next(&w, &bot.actor)), (1, Some(card.key)));
}

#[test]
fn an_expired_claim_is_taken_over() {
    let w = World::new();
    let a = w.agent("casa", "first", Role::Member).actor;
    let b = w.agent("casa", "second", Role::Member).actor;
    let card = add(&w, "Card");
    let heartbeat = |agent, lease| claims::heartbeat(&w.app, agent, "casa", "CAS-1", lease);

    let held = claim(&w, &a, this("CAS-1"))
        .unwrap()
        .unwrap()
        .claim
        .unwrap();
    assert_eq!(held.expires_at.0 - held.claimed_at.0, 15 * 60 * 1000);
    assert_eq!(
        (code(claim(&w, &b, this("CAS-1"))), next(&w, &b)),
        ("conflict", None)
    );
    assert_eq!(code(heartbeat(&b, None)), "conflict");
    assert!(heartbeat(&a, Some(3600)).unwrap().expires_at > held.expires_at);
    for lease in [59, 4 * 3600 + 1, -1, i64::MAX] {
        assert_eq!(code(heartbeat(&a, Some(lease))), "invalid");
    }
    // Claiming again what it holds renews: the claim, not a new one.
    let again = claim(&w, &a, this("CAS-1"))
        .unwrap()
        .unwrap()
        .claim
        .unwrap();
    assert_eq!(again.claimed_at, held.claimed_at);

    run_out(&w);
    // Reading alone says it, with nothing written.
    let seen = get(&w, "CAS-1");
    assert!(seen.claim.is_none() && seen.expired_claim.unwrap().agent.name == "first");
    assert_eq!(
        keys(
            &w,
            CardFilter {
                claimed: Some(false),
                ..CardFilter::default()
            }
        ),
        ["CAS-1"]
    );
    for late in [
        code(heartbeat(&a, None)),
        code(claims::release(&w.app, &a, "casa", "CAS-1")),
        code(claims::complete(&w.app, &a, "casa", "CAS-1")),
    ] {
        assert_eq!(late, "conflict");
    }

    assert_eq!(next(&w, &b).as_deref(), Some("CAS-1"));
    assert_eq!(
        code(claims::complete(&w.app, &a, "casa", "CAS-1")),
        "conflict"
    );
    let done = claims::complete(&w.app, &b, "casa", "CAS-1").unwrap();
    assert!(done.claim.is_none() && done.column.kind == Kind::Done);
    // The expiry is told once, as the first agent's, before what came after it.
    assert_eq!(
        verbs(&w, &card),
        [
            "created",
            "claimed",
            "claim_expired",
            "claimed",
            "completed"
        ]
    );
    let expiry = &history(&w, &card)[2];
    assert_eq!(expiry.actor.name, "first");
    assert!(expiry.payload["expired_at"].as_str().unwrap() < expiry.created_at.rfc3339().as_str());
}

#[test]
fn the_sweeper_only_tells_of_expiries() {
    let w = World::new();
    let a = w.agent("casa", "first", Role::Member).actor;
    let card = add(&w, "Card");
    claim(&w, &a, this("CAS-1")).unwrap();
    assert_eq!(claims::log_expired(&w.app).unwrap(), 0);
    run_out(&w);
    assert_eq!(claims::log_expired(&w.app).unwrap(), 1);
    assert_eq!(claims::log_expired(&w.app).unwrap(), 0);
    add(&w, "Outro");
    assert_eq!(verbs(&w, &card), ["created", "claimed", "claim_expired"]);
    // The same agent may take it again.
    assert_eq!(code(claim(&w, &a, this("CAS-1"))), "ok");
}

#[test]
fn a_claimed_card_is_its_holders_to_change() {
    let w = World::new();
    let holder = w.agent("casa", "holder", Role::Member).actor;
    let card = add(&w, "Card");
    add(&w, "Outro");
    claim(&w, &holder, this("CAS-1")).unwrap();

    let patch = CardPatch::default;
    let guarded = || {
        [
            CardPatch {
                title: Some("x".into()),
                ..patch()
            },
            CardPatch {
                description: Some("x".into()),
                ..patch()
            },
            CardPatch {
                assignee: Some(Some("ana".into())),
                ..patch()
            },
            CardPatch {
                archived: Some(true),
                ..patch()
            },
            move_to("Feito"),
        ]
    };
    for actor in [&w.ana, &w.root] {
        for patch in guarded() {
            assert_eq!(code(update(&w, actor, "CAS-1", patch)), "conflict");
        }
        let block = cards::add_blocker(&w.app, actor, "casa", "CAS-1", "CAS-2");
        assert_eq!(code(block), "conflict");
    }
    let steer = CardPatch {
        labels: Some(vec!["api".into()]),
        priority: Some(Priority::Urgent),
        place: Some(Place::Top),
        // What it is already is not a change.
        title: Some("Card".into()),
        ..patch()
    };
    assert_eq!(code(update(&w, &w.ana, "CAS-1", steer)), "ok");
    assert_eq!(
        code(comments::create(
            &w.app,
            &w.ana,
            "casa",
            "CAS-1",
            "oi".into()
        )),
        "ok"
    );
    assert_eq!(
        code(claims::release(&w.app, &w.ana, "casa", "CAS-1")),
        "forbidden"
    );

    let mut own = guarded().into_iter();
    for _ in 0..3 {
        assert_eq!(
            code(update(&w, &holder, "CAS-1", own.next().unwrap())),
            "ok"
        );
    }
    assert!(get(&w, "CAS-1").claim.is_some());
    claims::release(&w.app, &w.root, "casa", "CAS-1").unwrap();
    assert!(get(&w, "CAS-1").claim.is_none());
    assert_eq!(code(update(&w, &w.ana, "CAS-1", move_to("A fazer"))), "ok");
    let released = history(&w, &card)
        .into_iter()
        .find(|event| event.verb == "released");
    assert_eq!(released.unwrap().payload["agent"], "holder");
}

#[test]
fn a_released_card_goes_back_to_where_the_claim_took_it_from() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    let (app, bot_id, bot) = (&w.app, bot.id, bot.actor);
    let release = |by: &Actor| claims::release(app, by, "casa", "CAS-2").unwrap();
    let column = || get(&w, "CAS-2").column.name;
    let [_, card, _] = ["um", "dois", "três"].map(|title| add(&w, title));
    let last = || history(&w, &card).pop().unwrap();

    // To its place, too, and the event says so.
    claim(&w, &bot, this("CAS-2")).unwrap();
    assert_eq!(column(), "Em andamento");
    release(&bot);
    assert_eq!(keys(&w, CardFilter::default()), ["CAS-1", "CAS-2", "CAS-3"]);
    let event = last();
    assert_eq!(event.verb, "released");
    let payload = &event.payload;
    assert_eq!(
        (&payload["from"], &payload["to"]),
        (&json!("Em andamento"), &json!("A fazer"))
    );

    // An admin's release and a deactivated agent's do the same. The column may have another name by then.
    claim(&w, &bot, this("CAS-2")).unwrap();
    let renamed = ColumnPatch {
        name: Some("Fila".into()),
        ..ColumnPatch::default()
    };
    boards::update_column(app, &w.root, "casa", "Board", "A fazer", renamed).unwrap();
    release(&w.root);
    assert_eq!(column(), "Fila");

    // Moved since, even if back again: it stays where somebody put it.
    claim(&w, &bot, this("CAS-2")).unwrap();
    let review = NewColumn {
        name: "Revisão".into(),
        kind: Kind::Doing,
        place: None,
    };
    boards::create_column(app, &w.root, "casa", "Board", review).unwrap();
    for to in ["Revisão", "Em andamento"] {
        update(&w, &bot, "CAS-2", move_to(to)).unwrap();
    }
    release(&bot);
    assert_eq!(
        (column(), last().payload["to"].is_null()),
        ("Em andamento".into(), true)
    );

    // Claimed where it was: the claim did not move it.
    claim(&w, &bot, this("CAS-2")).unwrap();
    release(&bot);
    assert_eq!(column(), "Em andamento");

    // An expired claim leaves it, and so does the release of the next one.
    update(&w, &w.ana, "CAS-2", move_to("Fila")).unwrap();
    claim(&w, &bot, this("CAS-2")).unwrap();
    run_out(&w);
    claims::log_expired(app).unwrap();
    assert_eq!(column(), "Em andamento");
    claim(&w, &bot, this("CAS-2")).unwrap();
    release(&bot);
    assert_eq!(column(), "Em andamento");

    update(&w, &w.ana, "CAS-2", move_to("Fila")).unwrap();
    claim(&w, &bot, this("CAS-2")).unwrap();
    agents::deactivate(app, &w.root, "casa", &bot_id).unwrap();
    assert_eq!((column(), last().verb), ("Fila".into(), "released".into()));
}

#[test]
fn a_claim_ends_when_its_card_leaves_doing() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member).actor;
    let archive = CardPatch {
        archived: Some(true),
        ..CardPatch::default()
    };
    for (title, patch, last) in [
        ("feito", move_to("Feito"), vec!["claimed", "completed"]),
        (
            "de volta",
            move_to("A fazer"),
            vec!["claimed", "released", "moved"],
        ),
        ("arquivo", archive, vec!["claimed", "released", "archived"]),
    ] {
        let card = add(&w, title);
        claim(&w, &bot, this(&card.key)).unwrap();
        let card = update(&w, &bot, &card.key, patch).unwrap();
        assert!(card.claim.is_none() && card.expired_claim.is_none());
        assert_eq!(verbs(&w, &card)[1..], last);
    }
}

// ---- The API and the pages ----

#[tokio::test]
async fn the_api_does_a_whole_job() {
    let w = World::new();
    let token = w.agent("casa", "bot", Role::Member).token;
    let api = |method: &'static str, path: &str, body| {
        let path = format!("/workspaces/casa{path}");
        let (w, token) = (&w, &token);
        async move { w.api(token, method, &path, body).await }
    };
    let new = json!({
        "title": "Limitar login", "description": "Um texto longo", "priority": "high",
        "assignee": "bot", "place": "top",
    });
    let (status, card) = api("POST", "/cards", Some(new)).await;
    assert_eq!(
        (status, &card["key"]),
        (StatusCode::CREATED, &json!("CAS-1"))
    );
    let (status, _) = api(
        "POST",
        "/cards",
        Some(json!({ "title": "x", "state": "y" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (_, compact) = api("GET", "/cards?ready=true&kind=todo&limit=10", None).await;
    assert_eq!(
        compact,
        json!({ "items": [{
            "key": "CAS-1", "title": "Limitar login", "column": "A fazer", "kind": "todo",
            "priority": "high", "assignee": "bot", "ready": true, "version": 1,
        }], "next_cursor": null })
    );
    let (_, full) = api("GET", "/cards?view=full", None).await;
    assert_eq!(full["items"][0], card);

    let (_, claimed) = api(
        "POST",
        "/cards/claim",
        Some(json!({ "lease_seconds": 120 })),
    )
    .await;
    assert_eq!(claimed["card"]["claim"]["lease_seconds"], 120);
    let (_, none) = api("POST", "/cards/claim", Some(json!({}))).await;
    assert_eq!(none, json!({ "card": null }));
    let (status, _) = api("POST", "/cards/cas-1/heartbeat", None).await;
    assert_eq!(status, StatusCode::OK);
    let lease = Some(json!({ "lease_seconds": 600 }));
    let (_, renewed) = api("POST", "/cards/CAS-1/heartbeat", lease).await;
    assert_eq!(renewed["lease_seconds"], 600);

    let (_, card) = api("PATCH", "/cards/CAS-1", Some(json!({ "assignee": null }))).await;
    assert_eq!(card["assignee"], json!(null));
    let stale = Some(json!({ "version": 1, "title": "y" }));
    let (status, error) = api("PATCH", "/cards/CAS-1", stale).await;
    assert_eq!(
        (status, &error["error"]["current_version"]),
        (StatusCode::CONFLICT, &card["version"])
    );

    let body = Some(json!({ "body": "Pronto" }));
    let (status, comment) = api("POST", "/cards/CAS-1/comments", body).await;
    assert_eq!(
        (status, &comment["author"]["name"]),
        (StatusCode::CREATED, &json!("bot"))
    );
    let (_, done) = api("POST", "/cards/CAS-1/complete", None).await;
    assert_eq!(done["column"]["kind"], "done");

    api("POST", "/cards", Some(json!({ "title": "Depois" }))).await;
    let (status, blocked) = api("PUT", "/cards/CAS-1/blockers/CAS-2", None).await;
    assert_eq!(
        (status, &blocked["blocked_by"][0]["done"]),
        (StatusCode::OK, &json!(false))
    );
    let columns = "/boards/Board/columns";
    let review = json!({ "name": "Revisão", "kind": "doing", "place": { "before": "Feito" } });
    assert_eq!(
        api("POST", columns, Some(review)).await.0,
        StatusCode::CREATED
    );
    let deleted = api("DELETE", &format!("{columns}/Revis%C3%A3o"), None).await;
    assert_eq!(deleted.0, StatusCode::NO_CONTENT);

    api("POST", "/boards", Some(json!({ "name": "Outro" }))).await;
    let patch = |body| api("PATCH", "/boards/Outro", Some(body));
    let (status, archived) = patch(json!({ "archived": true })).await;
    assert!(status == StatusCode::OK && archived["archived_at"].is_string());
    let (_, list) = api("GET", "/boards?archived=true", None).await;
    assert_eq!(list["items"][0]["name"], "Outro");
    let (_, list) = api("GET", "/boards", None).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    let (status, refused) = patch(json!({ "name": "x" })).await;
    assert_eq!(
        (status, &refused["error"]["code"]),
        (StatusCode::CONFLICT, &json!("conflict"))
    );
    let (_, back) = patch(json!({ "archived": false })).await;
    assert!(back["archived_at"].is_null(), "{back}");
    for body in [json!({}), json!({ "name": "x", "archived": true })] {
        assert_eq!(patch(body).await.0, StatusCode::BAD_REQUEST);
    }
}

struct Browser<'w>(&'w World, String);

impl<'w> Browser<'w> {
    fn new(w: &'w World, username: &str) -> Self {
        let secret = log_in(&w.app, username, PASSWORD, "test").unwrap();
        Self(w, format!("feedme_session={secret}"))
    }

    async fn send(&self, method: &str, path: &str, body: String) -> (StatusCode, String, String) {
        let kind = if body.starts_with("--limit") {
            "multipart/form-data; boundary=limit"
        } else {
            "application/x-www-form-urlencoded"
        };
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::COOKIE, &self.1)
            .header(header::ACCEPT_LANGUAGE, "pt-BR")
            .header(header::CONTENT_TYPE, kind)
            .body(Body::from(body))
            .unwrap();
        let response = self.0.send(request).await;
        let location = response.headers().get(header::LOCATION);
        let location = location
            .map_or("", |value| value.to_str().unwrap())
            .to_owned();
        (response.status(), location, text(response).await)
    }

    async fn get(&self, path: &str) -> String {
        let (status, _, page) = self.send("GET", path, String::new()).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        page
    }
}

#[tokio::test]
async fn pages_follow_the_work() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member).actor;
    let new = NewCard {
        description: "Um **texto** <script>".into(),
        ..new("<b>Card</b>")
    };
    let card = cards::create(&w.app, &w.ana, "casa", new).unwrap();
    add(&w, "Base");
    let ana = Browser::new(&w, "ana");

    let working = format!("id=\"card-{}\" class=\"card working\"", card.id);
    assert!(!ana.get("/w/casa/board").await.contains(&working));
    claim(&w, &bot, this("CAS-1")).unwrap();
    let board = ana.get("/w/casa/board").await;
    assert!(board.contains(&working) && board.contains("&lt;b&gt;Card"));
    let id = boards::get(&w.app, &w.ana, "casa", None).unwrap().id;
    let columns = ana.get(&format!("/w/casa/board/columns?board={id}")).await;
    assert!(columns.starts_with("<div class=\"board\"") && board.contains(&columns));

    let page = ana.get("/w/casa/cards/CAS-1").await;
    assert!(page.contains("<strong>texto</strong>") && !page.contains("<script>"));
    assert!(page.contains("está trabalhando neste card"));
    for part in ["content", "history"] {
        assert!(
            page.contains(&ana.get(&format!("/w/casa/cards/CAS-1/{part}")).await),
            "{part}"
        );
    }

    // Expired, with nothing having written it down yet.
    run_out(&w);
    assert!(!ana.get("/w/casa/board").await.contains(&working));
    assert!(
        ana.get("/w/casa/cards/CAS-1/content")
            .await
            .contains("expirou")
    );
    let expired = "ficou sem sinal e perdeu";
    let history = ana.get("/w/casa/cards/CAS-1/history").await;
    assert_eq!(history.matches(expired).count(), 1);
    claims::log_expired(&w.app).unwrap();
    let history = ana.get("/w/casa/cards/CAS-1/history").await;
    assert_eq!(history.matches(expired).count(), 1);
}

#[tokio::test]
async fn an_open_page_hears_that_its_board_was_archived() {
    let w = World::new();
    let ana = Browser::new(&w, "ana");
    let old = boards::create(&w.app, &w.root, "casa", "Old").unwrap();
    // What the page asks for again as things happen.
    let live = format!("/w/casa/board/columns?board={}", old.id);
    let notice = "Este board está arquivado";
    assert!(!ana.get(&live).await.contains(notice));
    boards::set_archived(&w.app, &w.root, "casa", &old.id, true).unwrap();
    assert!(ana.get(&live).await.contains(notice));
    let page = ana.get(&format!("/w/casa/board?board={}", old.id)).await;
    assert_eq!(page.matches(notice).count(), 1);
}

#[tokio::test]
async fn admins_manage_boards_and_columns_with_plain_forms() {
    let w = World::new();
    let app = &w.app;
    let root = Browser::new(&w, "root");
    let first = boards::get(app, &w.root, "casa", None).unwrap();
    let settings = format!("/w/casa/boards/{}", first.id);
    let page = root.get(&settings).await;
    let (_, token) = page.split_once("name=\"csrf\" value=\"").unwrap();
    let token = token.split('"').next().unwrap();
    let body = |fields: &[(&str, &str)]| {
        let mut fields = fields.to_vec();
        fields.push(("csrf", token));
        serde_urlencoded::to_string(fields).unwrap()
    };
    let names = || {
        let board = boards::get(app, &w.root, "casa", Some(&first.id)).unwrap();
        let names = board.columns.into_iter().map(|column| column.name);
        names.collect::<Vec<_>>()
    };
    let id = |name: &str| {
        let board = boards::get(app, &w.root, "casa", Some(&first.id)).unwrap();
        board
            .columns
            .into_iter()
            .find(|c| c.name == name)
            .unwrap()
            .id
    };
    let does = async |fields: &[(&str, &str)]| {
        let (status, to, _) = root.send("POST", &settings, body(fields)).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{fields:?}");
        to
    };
    // The page comes back with the reason, once, and without losing what was typed.
    let refuses = async |fields: &[(&str, &str)], status: StatusCode, why: &str| {
        let (found, _, page) = root.send("POST", &settings, body(fields)).await;
        assert!(found == status && page.contains(why), "{found} {page}");
        assert_eq!(page.matches("role=\"alert\"").count(), 1, "{page}");
        page
    };

    // Only admins see the way in, and only they get in, whatever they post.
    let link = format!("href=\"{settings}\"");
    assert!(root.get("/w/casa/board").await.contains(&link));
    for name in ["ana", "rui"] {
        let browser = Browser::new(&w, name);
        assert!(!browser.get("/w/casa/board").await.contains(&link));
        let refused = browser.send("GET", &settings, String::new()).await.0;
        assert_eq!(refused, StatusCode::FORBIDDEN);
        let (_, page) = browser
            .get("/w/casa/board")
            .await
            .split_once("name=\"csrf\" value=\"")
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .unwrap();
        let own = page.split('"').next().unwrap().to_owned();
        for action in ["archive", "create_board", "rename_board"] {
            let form = [("action", action), ("name", "x"), ("csrf", own.as_str())];
            let form = serde_urlencoded::to_string(form).unwrap();
            let refused = browser.send("POST", &settings, form).await.0;
            assert_eq!(refused, StatusCode::FORBIDDEN);
        }
    }
    let forged = "action=create_board&name=x&csrf=x".to_owned();
    let refused = root.send("POST", &settings, forged).await.0;
    assert_eq!(refused, StatusCode::FORBIDDEN);
    let elsewhere = format!("/w/loja/boards/{}", first.id);
    let hidden = root.send("GET", &elsewhere, String::new()).await.0;
    assert_eq!(hidden, StatusCode::NOT_FOUND);

    // A new column goes after the last of its kind.
    does(&[
        ("action", "create_column"),
        ("name", "Revisão"),
        ("kind", "doing"),
    ])
    .await;
    assert_eq!(names(), ["A fazer", "Em andamento", "Revisão", "Feito"]);
    let review = id("Revisão");
    let to = does(&[
        ("action", "column_later"),
        ("column", &review),
        ("name", ""),
    ])
    .await;
    assert_eq!(names(), ["A fazer", "Em andamento", "Feito", "Revisão"]);
    // At the end its arrow is off, and the focus goes to the other one.
    let page = root.get(&to).await;
    assert_eq!(page.matches(" autofocus").count(), 1, "{page}");
    let focused = page
        .split("<button")
        .find(|tag| tag.contains(" autofocus"))
        .unwrap();
    assert!(focused.contains("Subir Revisão"), "{focused}");
    does(&[("action", "column_later"), ("column", &review)]).await;
    does(&[("action", "column_earlier"), ("column", &review)]).await;
    assert_eq!(names(), ["A fazer", "Em andamento", "Revisão", "Feito"]);
    let to = does(&[
        ("action", "rename_column"),
        ("column", &review),
        ("name", "QA"),
    ])
    .await;
    // The focus stays in the name that was saved.
    let page = root.get(&to).await;
    assert_eq!(page.matches(" autofocus").count(), 1, "{page}");
    let focused = page.split("<input").find(|tag| tag.contains(" autofocus"));
    assert!(focused.unwrap().contains("Nome da coluna QA"), "{page}");

    let conflict = StatusCode::CONFLICT;
    let page = refuses(
        &[
            ("action", "rename_column"),
            ("column", &review),
            ("name", "feito"),
        ],
        conflict,
        "já tem uma coluna com esse nome",
    )
    .await;
    assert!(page.contains("value=\"feito\""), "{page}");
    // Right after the row of the name, and once.
    assert_eq!(page.matches("id=\"refusal\"").count(), 1, "{page}");
    let (_, after_it) = page.split_once("value=\"feito\"").unwrap();
    let form = after_it.split("</form>").next().unwrap();
    assert!(form.contains("id=\"refusal\""), "{page}");
    // Each button says which name it changes, beginning with the words on it. A name may be of either direction.
    for label in [
        "Renomear este board",
        "Renomear a coluna QA",
        "Renomear a coluna Feito",
    ] {
        assert_eq!(
            page.matches(&format!("aria-label=\"{label}\"")).count(),
            1,
            "{label}"
        );
    }
    let names = page
        .split("<input")
        .filter(|tag| tag.contains(" name=\"name\""));
    assert!(names.clone().count() > 4 && names.clone().all(|tag| tag.contains(" dir=\"auto\"")));
    let taken = [
        ("action", "create_column"),
        ("name", "QA"),
        ("kind", "done"),
    ];
    let page = refuses(&taken, conflict, "já tem uma coluna").await;
    assert!(page.contains("value=\"done\" selected"), "{page}");
    let empty = [("action", "rename_board"), ("name", " ")];
    refuses(&empty, StatusCode::UNPROCESSABLE_ENTITY, "Escreva um nome").await;

    let card = add(&w, "Card");
    update(&w, &w.ana, &card.key, move_to("QA")).unwrap();
    let delete = [("action", "delete_column"), ("column", review.as_str())];
    refuses(&delete, conflict, "esta tem 1 card.").await;
    let archived = CardPatch {
        archived: Some(true),
        ..CardPatch::default()
    };
    update(&w, &w.ana, &card.key, archived).unwrap();
    refuses(&delete, conflict, "esta tem 1 card arquivado.").await;
    update(&w, &w.ana, &card.key, move_to("Feito")).unwrap();
    let to = does(&delete).await;
    let page = root.get(&to).await;
    let focused = page.split("<input").find(|tag| tag.contains(" autofocus"));
    assert!(focused.unwrap().contains("Nome da coluna Feito"), "{page}");
    refuses(&delete, StatusCode::NOT_FOUND, "excluiu essa coluna").await;
    let last = id("Feito");
    // The last of its kind, whether or not it has cards.
    boards::get(app, &w.root, "casa", None).unwrap();
    let doing = id("Em andamento");
    refuses(
        &[("action", "delete_column"), ("column", &last)],
        conflict,
        "arquivado",
    )
    .await;
    refuses(
        &[("action", "delete_column"), ("column", &doing)],
        conflict,
        "última do tipo",
    )
    .await;

    let archive = [("action", "archive")];
    refuses(&archive, conflict, "Este é o único board").await;
    let second = does(&[("action", "create_board"), ("name", "Outro")]).await;
    assert_ne!(second, settings);
    refuses(
        &[("action", "create_board"), ("name", "outro")],
        conflict,
        "talvez arquivado",
    )
    .await;
    // Whatever is done to the board leaves the focus on what says so: its name, or a note.
    let focused = |page: &str| {
        assert_eq!(page.matches(" autofocus").count(), 1, "{page}");
        let (before, after) = page.split_once(" autofocus").unwrap();
        let tag = before.rsplit('<').next().unwrap();
        let words = after.split("</p>").next().unwrap();
        format!("<{tag}{words}")
    };
    let created = focused(&root.get(&second).await);
    assert!(created.starts_with("<input") && created.contains("value=\"Outro\""));
    let to = does(&[("action", "rename_board"), ("name", "Primeiro")]).await;
    let renamed = focused(&root.get(&to).await);
    assert!(renamed.starts_with("<input") && renamed.contains("value=\"Primeiro\""));
    let to = does(&archive).await;
    assert!(to.starts_with(&settings), "{to}");
    let page = root.get(&to).await;
    assert!(page.contains("está arquivado"));
    assert!(focused(&page).contains("Primeiro</strong> foi arquivado"));
    let board = root.get(&format!("/w/casa/board?board={}", first.id)).await;
    assert!(board.contains("está arquivado"));
    let late = [("action", "create_column"), ("name", "x"), ("kind", "todo")];
    refuses(&late, conflict, "Restaure-o").await;
    // From the other board's page.
    assert!(root.get(&second).await.contains(&first.id));
    let restore = body(&[("action", "restore"), ("board", &first.id)]);
    let (_, to, _) = root.send("POST", &second, restore).await;
    assert!(to.starts_with(&settings), "{to}");
    assert!(focused(&root.get(&to).await).contains("voltou para a lista"));
    assert_eq!(
        boards::get(app, &w.root, "casa", None).unwrap().name,
        "Primeiro"
    );
}

#[tokio::test]
async fn members_comment_on_the_page() {
    let w = World::new();
    add(&w, "Card");
    let ana = Browser::new(&w, "ana");
    let path = "/w/casa/cards/CAS-1";
    let page = ana.get(path).await;
    let (_, form) = page.split_once("class=\"comment-form\"").unwrap();
    let (_, csrf) = form.split_once("name=\"csrf\" value=\"").unwrap();
    let csrf = csrf.split_once('"').unwrap().0;

    let form = |csrf: &str| {
        let part = |name: &str, value: &str| {
            format!("--limit\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
        };
        part("csrf", csrf) + &part("body", "a\r\nb") + "--limit--\r\n"
    };
    assert_eq!(
        ana.send("POST", path, form("x")).await.0,
        StatusCode::FORBIDDEN
    );
    let (status, location, _) = ana.send("POST", path, form(csrf)).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let comment = &comments::list(&w.app, &w.ana, "casa", "CAS-1", &all())
        .unwrap()
        .items[0];
    assert_eq!(comment.body, "a\nb");
    assert_eq!(location, format!("{path}#comment-{}", comment.id));
    assert!(
        ana.get(path)
            .await
            .contains(&format!("id=\"comment-{}\"", comment.id))
    );

    // A viewer reads, and is offered no form.
    let page = Browser::new(&w, "rui").get(path).await;
    assert!(page.contains("a\nb") && !page.contains("comment-form"));
    let outsider = Browser::new(&w, "outsider");
    for path in [
        path,
        "/w/casa/cards/CAS-1/content",
        "/w/casa/cards/CAS-1/history",
    ] {
        assert_eq!(
            outsider.send("GET", path, String::new()).await.0,
            StatusCode::NOT_FOUND
        );
    }
}

/// A card shows 50 comments at a time.
#[tokio::test]
async fn a_corrected_comment_is_on_the_page_that_follows() {
    let w = World::new();
    add(&w, "Card");
    let ids: Vec<String> = (0..120)
        .map(|n| {
            comments::create(&w.app, &w.ana, "casa", "CAS-1", format!("n{n}"))
                .unwrap()
                .id
        })
        .collect();
    let ana = Browser::new(&w, "ana");
    let path = "/w/casa/cards/CAS-1";
    for (n, latest) in [
        (0, false),
        (19, false),
        (20, false),
        (69, false),
        (70, true),
        (119, true),
    ] {
        let id = &ids[n];
        let edit = format!("{path}/comments/{id}/edit");
        let form = ana.get(&edit).await;
        let (_, rest) = form.split_once("class=\"comment-form\"").unwrap();
        let (_, csrf) = rest.split_once("name=\"csrf\" value=\"").unwrap();
        let csrf = csrf.split_once('"').unwrap().0;
        let body = serde_urlencoded::to_string([("csrf", csrf), ("body", "better")]).unwrap();
        let (status, location, _) = ana.send("POST", &edit, body).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        // Giving up leads there as well.
        assert!(
            form.contains(&format!("href=\"{location}\"")),
            "{n}: {location}"
        );
        let (page, at) = location.split_once('#').unwrap();
        assert_eq!(at, format!("comment-{id}"));
        assert_eq!(page == path, latest, "{n}: {page}");
        assert!(
            ana.get(page).await.contains(&format!("id=\"{at}\"")),
            "{n}: {page}"
        );
    }
}

#[tokio::test]
async fn every_event_of_the_board_is_described() {
    let w = World::new();
    let app = &w.app;
    let bot = w.agent("casa", "bot", Role::Member).actor;
    add(&w, "Card");
    add(&w, "Base");
    let patch = CardPatch::default;
    boards::create(app, &w.root, "casa", "Outro").unwrap();
    boards::rename(app, &w.root, "casa", "Outro", "Marketing").unwrap();
    boards::set_card_prefix(app, &w.root, "casa", "FM").unwrap();
    let column = NewColumn {
        name: "Ideias".into(),
        kind: Kind::Todo,
        place: None,
    };
    boards::create_column(app, &w.root, "casa", "Board", column).unwrap();
    let change = ColumnPatch {
        name: Some("Triagem".into()),
        place: Some(Place::Top),
    };
    boards::update_column(app, &w.root, "casa", "Board", "Ideias", change).unwrap();
    boards::delete_column(app, &w.root, "casa", "Board", "Triagem").unwrap();
    boards::set_archived(app, &w.root, "casa", "Marketing", true).unwrap();
    boards::set_archived(app, &w.root, "casa", "Marketing", false).unwrap();
    let change = CardPatch {
        title: Some("Outro título".into()),
        priority: Some(Priority::Medium),
        assignee: Some(Some("bot".into())),
        ..patch()
    };
    update(&w, &w.ana, "CAS-1", change).unwrap();
    update(
        &w,
        &w.ana,
        "CAS-1",
        CardPatch {
            place: Some(Place::Bottom),
            ..patch()
        },
    )
    .unwrap();
    update(&w, &w.ana, "CAS-2", move_to("Em andamento")).unwrap();
    for archived in [true, false] {
        update(
            &w,
            &w.ana,
            "CAS-2",
            CardPatch {
                archived: Some(archived),
                ..patch()
            },
        )
        .unwrap();
    }
    cards::add_blocker(app, &w.ana, "casa", "CAS-2", "CAS-1").unwrap();
    cards::remove_blocker(app, &w.ana, "casa", "CAS-2", "CAS-1").unwrap();
    let comment = comments::create(app, &w.ana, "casa", "CAS-1", "oi".into()).unwrap();
    let upload = attachments::Upload::new("log.txt", b"x".to_vec()).unwrap();
    let owner = attachments::Owner::Card("CAS-1".into());
    let file = attachments::attach(app, &w.ana, "casa", &owner, &upload).unwrap();
    attachments::remove(app, &w.ana, "casa", &file.file.id).unwrap();
    comments::edit(app, &w.ana, "casa", "CAS-1", &comment.id, "olá".into()).unwrap();
    claim(&w, &bot, this("CAS-1")).unwrap();
    claims::release(app, &w.root, "casa", "CAS-1").unwrap();
    claim(&w, &bot, this("CAS-1")).unwrap();
    run_out(&w);
    claim(&w, &bot, this("CAS-1")).unwrap();
    claims::complete(app, &bot, "casa", "CAS-1").unwrap();

    let ana = Browser::new(&w, "ana");
    let feed = ana.get("/w/casa/activity").await;
    // What the feed falls back to for an event that no module describes.
    for raw in ["card: ", "board: ", "column: ", "workspace: "] {
        assert!(!feed.contains(raw), "{raw} in {feed}");
    }
    for words in [
        "o título, a prioridade (nenhuma → média) e o responsável (ninguém → bot)",
        ", que estava com <em><a class=\"who\"",
        "href=\"/w/casa/cards/CAS-1\">CAS-1 Outro título</a>",
    ] {
        assert!(feed.contains(words), "{words} in {feed}");
    }
    let found = ana.get("/w/casa/search?q=outro").await;
    let href = format!("/w/casa/cards/{}", get(&w, "CAS-1").id);
    assert!(found.contains(&href));
    assert!(ana.get(&href).await.contains("Outro título"));
}

#[tokio::test]
async fn texts_link_to_wiki_pages() {
    let w = World::new();
    let page = wiki::NewPage {
        title: "Guia de deploy".into(),
        ..Default::default()
    };
    wiki::create(&w.app, &w.ana, "casa", page).unwrap();
    let described = NewCard {
        // The block is never closed: the comment's link must survive it.
        description: "Ver [[guia-de-deploy]] e [[nao-existe]]\n\n```\naberto".into(),
        ..new("Card")
    };
    cards::create(&w.app, &w.ana, "casa", described).unwrap();
    let body = "Segui [[guia-de-deploy|o guia]]".to_owned();
    comments::create(&w.app, &w.ana, "casa", "CAS-1", body).unwrap();
    let page = Browser::new(&w, "rui").get("/w/casa/cards/CAS-1").await;
    for text in ["Guia de deploy</a>", "o guia</a>"] {
        assert!(page.contains(text), "{text} in {page}");
    }
    assert!(page.contains("nao-existe</span>"));
}

/// The markup of a card on the board.
fn on_the_board<'a>(board: &'a str, card: &Card) -> &'a str {
    let (_, rest) = board
        .split_once(&format!("id=\"card-{}\"", card.id))
        .unwrap();
    rest.split_once("</article>").unwrap().0
}

#[tokio::test]
async fn a_card_says_who_works_on_it_and_who_went_silent() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    let card = add(&w, "Card");
    let ana = Browser::new(&w, "ana");
    let assign = CardPatch {
        assignee: Some(Some("bot".into())),
        ..CardPatch::default()
    };
    update(&w, &w.ana, "CAS-1", assign).unwrap();
    let board = ana.get("/w/casa/board").await;
    let shown = on_the_board(&board, &card);
    // Assigned is not at work.
    assert!(shown.contains("avatar agent\"") && !shown.contains("holder"));

    claim(&w, &bot.actor, this("CAS-1")).unwrap();
    comments::create(&w.app, &bot.actor, "casa", "CAS-1", "oi".into()).unwrap();
    let link = format!(
        "href=\"/w/casa/activity?actor={}\"",
        bot.actor.id().unwrap()
    );
    let board = ana.get("/w/casa/board").await;
    let shown = on_the_board(&board, &card);
    assert!(
        shown.contains("<span>bot</span>") && board.contains("class=\"card working\""),
        "{shown}"
    );
    assert!(shown.contains("aria-label=\"bot (agente), em andamento\""));
    assert!(shown.contains("avatar agent at-work") && shown.contains(&link));
    let page = ana.get("/w/casa/cards/CAS-1/content").await;
    // Its claim, its assignee and the author of its comment.
    assert_eq!(page.matches("avatar agent at-work").count(), 3);

    run_out(&w);
    let board = ana.get("/w/casa/board").await;
    let shown = on_the_board(&board, &card);
    assert!(shown.contains("bot ficou sem sinal") && shown.contains(&link));
    assert!(!board.contains("at-work"));
    assert!(
        !ana.get("/w/casa/cards/CAS-1/content")
            .await
            .contains("at-work")
    );

    // Once somebody finishes the card, who went silent on it is no news.
    update(&w, &w.ana, "CAS-1", move_to("Feito")).unwrap();
    let board = ana.get("/w/casa/board").await;
    assert!(!on_the_board(&board, &card).contains("sem sinal"));
}

#[tokio::test]
async fn the_last_sign_of_life_survives_another_lease() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member).actor;
    let card = add(&w, "Card");
    let ana = Browser::new(&w, "ana");
    claim(&w, &bot, this("CAS-1")).unwrap();
    // As if claimed ten minutes ago.
    let past =
        "UPDATE card_claims SET claimed_at = claimed_at - 600000, expires_at = expires_at - 600000";
    w.execute(past, []).unwrap();
    let board = ana.get("/w/casa/board").await;
    let shown = on_the_board(&board, &card);
    assert!(
        shown.contains("Último sinal de vida") && shown.contains(">há 10\u{a0}min<"),
        "{shown}"
    );
    let page = ana.get("/w/casa/cards/CAS-1/content").await;
    assert_eq!(page.matches(">há 10\u{a0}min<").count(), 2, "{page}");

    for lease in [Some(4 * 60 * 60), Some(60), None] {
        w.execute("UPDATE card_claims SET expires_at = expires_at - 1000", [])
            .unwrap();
        let before = feedme::time::Timestamp::now();
        let sign = claims::heartbeat(&w.app, &bot, "casa", "CAS-1", lease)
            .unwrap()
            .last_sign();
        assert!(
            before <= sign && sign <= feedme::time::Timestamp::now(),
            "{lease:?}"
        );
        let board = ana.get("/w/casa/board").await;
        assert!(on_the_board(&board, &card).contains(">agora<"));
        // The claim is still ten minutes old.
        let page = ana.get("/w/casa/cards/CAS-1/content").await;
        assert_eq!(page.matches(">há 10\u{a0}min<").count(), 1, "{page}");
    }
}

#[tokio::test]
async fn the_feed_shows_how_comments_begin() {
    let w = World::new();
    add(&w, "Card");
    let ana = Browser::new(&w, "ana");
    let long = format!("## Pronto <b>\n\n{}", "resto ".repeat(50));
    let id = comments::create(&w.app, &w.ana, "casa", "CAS-1", long)
        .unwrap()
        .id;
    let feed = ana.get("/w/casa/activity").await;
    assert!(
        feed.contains("<p class=\"quote\">Pronto") && !feed.contains("resto"),
        "{feed}"
    );
    assert!(
        ana.get("/w/casa/activity/feed")
            .await
            .contains("class=\"quote\"")
    );
    // Looked up, so it follows an edit, and the event has no copy.
    comments::edit(&w.app, &w.ana, "casa", "CAS-1", &id, "**Mudou**".into()).unwrap();
    let feed = ana.get("/w/casa/activity").await;
    assert_eq!(feed.matches("<p class=\"quote\">Mudou</p>").count(), 2);
    assert_eq!(
        w.count("SELECT count(*) FROM events WHERE payload LIKE '%Pronto%'"),
        0
    );

    // Not from another workspace, even by its id.
    members::set(&w.app, &w.root, "loja", "ana", Role::Viewer).unwrap();
    let found = comments::openings(&w.app, &w.ana, "loja", &[&id]).unwrap();
    assert!(found.is_empty());
    let refused = comments::openings(&w.app, &w.outsider, "casa", &[&id]);
    assert_eq!(code(refused), "not_found");
}

#[tokio::test]
async fn a_page_tells_whose_activity_it_is() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member).actor;
    let hidden = w.agent("loja", "hidden", Role::Member).actor;
    let ana = Browser::new(&w, "ana");
    let url = |actor: &Actor| format!("/w/casa/activity?actor={}", actor.id().unwrap());
    for (actor, title) in [(&bot, "Atividade de bot<"), (&w.ana, "Atividade de ")] {
        let page = ana.get(&url(actor)).await;
        assert!(page.contains(&format!("<h1>{title}")), "{title} in {page}");
        assert!(page.contains("href=\"/w/casa/activity\">Toda a atividade</a>"));
    }
    assert!(
        !ana.get("/w/casa/activity")
            .await
            .contains("Toda a atividade")
    );
    // Neither an agent nor a person of another workspace is named.
    for stranger in [&hidden, &w.outsider] {
        let page = ana.get(&url(stranger)).await;
        assert!(page.contains("<h1>Atividade</h1>"), "{page}");
    }
}

#[tokio::test]
async fn a_card_leads_to_its_column() {
    let w = World::new();
    let card = add(&w, "Card");
    let ana = Browser::new(&w, "ana");
    let page = ana.get("/w/casa/cards/CAS-1").await;
    let (board, column) = (&card.board.id, &card.column.id);
    let href = format!("/w/casa/board?board={board}#column-{column}");
    assert!(page.contains(&format!("href=\"{href}\"")));
    let board = ana.get(href.split('#').next().unwrap()).await;
    assert!(board.contains(&format!("id=\"column-{column}\"")));
}
