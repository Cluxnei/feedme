//! Several projects in a workspace: what is asked of one shows nothing of another, nothing is guessed, and what moves
//! keeps its keys, slugs, links and history.

mod common;

use common::{TestAgent, World};
use feedme::page::PageRequest;
use feedme::service::attachments::{self, Of, Owner, Upload};
use feedme::service::board::boards::{self, NewBoard, Which};
use feedme::service::board::cards::{self, Card, CardFilter, CardPatch, NewCard};
use feedme::service::board::claims::{self, ClaimRequest};
use feedme::service::board::{Kind, comments, mentions, pages};
use feedme::service::events::{self, Filter};
use feedme::service::projects::{self, NewProject, Project, ProjectPatch, Refusal};
use feedme::service::search::{self, Narrow};
use feedme::service::wiki::{self, Move, NewPage, PageInfo, View};
use feedme::service::{Actor, Role};
use feedme::{Error, Result};

fn all() -> PageRequest {
    PageRequest::default()
}

fn code<T>(result: Result<T>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(error) => error.code(),
    }
}

/// Why a rule of projects refused it.
fn why<T: std::fmt::Debug>(result: Result<T>) -> &'static str {
    match result.unwrap_err() {
        Error::Project(refusal) => refusal.name(),
        Error::Board(refusal) => refusal.name(),
        other => panic!("{other:?}"),
    }
}

/// `casa` with a second project, `site`, whose cards are `SIT-…`.
struct Two {
    w: World,
    bot: TestAgent,
    site: Project,
}

impl Two {
    fn new() -> Self {
        let w = World::new();
        let bot = w.agent("casa", "bot", Role::Member);
        let site = projects::create(&w.app, &bot.actor, "casa", named("Site")).unwrap();
        Self { w, bot, site }
    }

    fn card(&self, project: &str, title: &str) -> Card {
        let new = NewCard {
            title: title.into(),
            project: Some(project.into()),
            ..NewCard::default()
        };
        cards::create(&self.w.app, &self.w.ana, "casa", new).unwrap()
    }

    fn page(&self, project: &str, title: &str, body: &str) -> PageInfo {
        let new = NewPage {
            title: title.into(),
            body: body.into(),
            project: Some(project.into()),
            ..NewPage::default()
        };
        wiki::create(&self.w.app, &self.w.ana, "casa", new).unwrap()
    }

    fn archive(&self, project: &str, archived: bool) -> Result<Project> {
        let patch = ProjectPatch {
            archived: Some(archived),
            ..ProjectPatch::default()
        };
        projects::update(&self.w.app, &self.bot.actor, "casa", project, patch)
    }

    fn keys(&self, filter: CardFilter) -> Vec<String> {
        let list = cards::list(&self.w.app, &self.w.rui, "casa", &filter, &all()).unwrap();
        list.items.into_iter().map(|card| card.key).collect()
    }

    fn boards(&self, project: Option<&str>, archived: bool) -> Vec<(String, String)> {
        let which = Which {
            project: project.map(Into::into),
            archived,
        };
        let list = boards::list(&self.w.app, &self.w.rui, "casa", which, &all()).unwrap();
        let boards = list.items.into_iter();
        boards
            .map(|board| (board.project.slug, board.name))
            .collect()
    }

    fn found(&self, query: &str, project: Option<&str>) -> Vec<String> {
        let narrow = Narrow {
            kind: None,
            project,
        };
        let page = search::search(&self.w.app, &self.w.rui, "casa", query, narrow, &all());
        let mut found: Vec<_> = page
            .unwrap()
            .items
            .into_iter()
            .map(|hit| hit.title)
            .collect();
        found.sort();
        found
    }

    fn tree(&self, project: Option<&str>) -> Vec<String> {
        let tree = wiki::tree_of(&self.w.app, &self.w.rui, "casa", project).unwrap();
        tree.into_iter().map(|node| node.slug).collect()
    }

    fn slugs(&self, project: Option<&str>, archived: bool) -> Vec<String> {
        let filter = wiki::Filter {
            project: project.map(Into::into),
            archived,
            ..wiki::Filter::default()
        };
        let list = wiki::list(&self.w.app, &self.w.rui, "casa", &filter, &all()).unwrap();
        let mut slugs: Vec<_> = list.items.into_iter().map(|page| page.slug).collect();
        slugs.sort();
        slugs
    }

    /// The titles and names that the events of a project tell of.
    fn told(&self, project: &str) -> Vec<String> {
        let filter = Filter {
            project: Some(project.into()),
            ..Filter::default()
        };
        let page = PageRequest {
            limit: Some(100),
            cursor: None,
        };
        let list = events::list(&self.w.app, &self.w.rui, "casa", &filter, &page).unwrap();
        for event in &list.items {
            assert_eq!(event.project.as_ref().unwrap().slug, project, "{event:?}");
        }
        let events = list.items.into_iter();
        let mut told: Vec<String> = events
            .map(|event| {
                let payload = &event.payload;
                let name = payload["title"].as_str().or(payload["name"].as_str());
                name.unwrap_or_default().to_owned()
            })
            .collect();
        told.sort();
        told.dedup();
        told
    }
}

fn named(name: &str) -> NewProject {
    NewProject {
        name: name.into(),
        ..NewProject::default()
    }
}

fn card(title: &str) -> NewCard {
    NewCard {
        title: title.into(),
        ..NewCard::default()
    }
}

fn page(title: &str) -> NewPage {
    NewPage {
        title: title.into(),
        ..NewPage::default()
    }
}

#[test]
fn a_new_workspace_has_one_project_called_what_it_is() {
    let w = World::new();
    let all = projects::list(&w.app, &w.rui, "casa", false).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!((&*all[0].slug, &*all[0].name), ("casa", "Casa"));
    assert_eq!(all[0].card_prefix, "CAS");
    // Until somebody renames it, it follows the workspace, and then no more.
    feedme::service::workspaces::rename(&w.app, &w.root, "casa", "Lar").unwrap();
    let first = projects::get(&w.app, &w.rui, "casa", "casa").unwrap();
    assert_eq!(first.name, "Lar");
    let patch = ProjectPatch {
        name: Some("App".into()),
        slug: Some("app".into()),
        ..ProjectPatch::default()
    };
    projects::update(&w.app, &w.root, "casa", "casa", patch).unwrap();
    feedme::service::workspaces::rename(&w.app, &w.root, "casa", "Casa").unwrap();
    let first = projects::get(&w.app, &w.rui, "casa", "app").unwrap();
    assert_eq!((&*first.slug, &*first.name), ("app", "App"));
    assert_eq!(
        code(projects::get(&w.app, &w.rui, "casa", "casa")),
        "not_found"
    );
}

#[test]
fn projects_are_changed_by_whoever_may_change_boards_and_each_change_is_told() {
    let t = Two::new();
    let app = &t.w.app;
    let viewer = t.w.agent("casa", "viewer", Role::Viewer);
    for (actor, expected) in [
        (&t.w.root, "ok"),
        (&t.bot.actor, "ok"),
        (&t.w.ana, "forbidden"),
        (&t.w.rui, "forbidden"),
        (&viewer.actor, "forbidden"),
        (&t.w.outsider, "not_found"),
    ] {
        let name = format!("P {}", actor.id().unwrap());
        assert_eq!(
            code(projects::create(app, actor, "casa", named(&name))),
            expected
        );
        let rename = ProjectPatch {
            name: Some(name),
            ..ProjectPatch::default()
        };
        assert_eq!(
            code(projects::update(app, actor, "casa", "site", rename)),
            expected
        );
        let moved = boards::move_to(app, actor, "casa", "nothing", "site", None);
        assert_eq!(
            code(moved),
            if expected == "ok" {
                "not_found"
            } else {
                expected
            }
        );
    }
    assert_eq!(
        code(projects::list(app, &t.w.outsider, "casa", false)),
        "not_found"
    );

    let t = Two::new();
    let rename = |name: Option<&str>, slug: Option<&str>| {
        let patch = ProjectPatch {
            name: name.map(Into::into),
            slug: slug.map(Into::into),
            archived: None,
        };
        projects::update(&t.w.app, &t.bot.actor, "casa", &t.site.id, patch)
    };
    rename(Some("Loja"), Some("loja")).unwrap();
    // Nothing changes, and nothing is told.
    rename(Some("Loja"), Some("loja")).unwrap();
    t.archive("loja", true).unwrap();
    t.archive("loja", true).unwrap();
    assert_eq!(why(rename(Some("x"), None)), "project_archived");
    t.archive("loja", false).unwrap();
    let filter = Filter {
        subject_type: Some("project".into()),
        ..Filter::default()
    };
    let list = events::list(&t.w.app, &t.w.rui, "casa", &filter, &all()).unwrap();
    let verbs: Vec<_> = list.items.iter().rev().map(|event| &*event.verb).collect();
    assert_eq!(
        verbs,
        ["created", "renamed", "slug_changed", "archived", "restored"]
    );

    let both = ProjectPatch {
        name: Some("x".into()),
        archived: Some(true),
        ..ProjectPatch::default()
    };
    assert_eq!(
        code(projects::update(&t.w.app, &t.w.root, "casa", "loja", both)),
        "bad_request"
    );
}

#[test]
fn slugs_are_unique_that_of_the_first_project_included() {
    let t = Two::new();
    let create = |name: &str, slug: Option<&str>| {
        let new = NewProject {
            slug: slug.map(Into::into),
            ..named(name)
        };
        projects::create(&t.w.app, &t.bot.actor, "casa", new)
    };
    for slug in ["casa", "site"] {
        assert_eq!(why(create("Outro", Some(slug))), "project_slug_taken");
        let made = create(slug, None).unwrap();
        assert_eq!(made.slug, format!("{slug}-2"));
    }
    assert_eq!(code(create("x", Some("Não"))), "invalid");
    assert_eq!(create("Ação & Reação", None).unwrap().slug, "acao-reacao");
    assert_eq!(create("日本", None).unwrap().slug, "project");
}

/// Whatever moves and is renamed, no key can be made twice.
#[test]
fn a_prefix_belongs_to_the_project_that_made_cards_with_it() {
    let t = Two::new();
    let app = &t.w.app;
    let set = |project: &str, prefix: &str| {
        boards::set_card_prefix_of(app, &t.w.root, "casa", Some(project), prefix)
    };
    let first = t.card("casa", "one");
    assert_eq!(
        (&*first.key, &*t.card("site", "two").key),
        ("CAS-1", "SIT-1")
    );
    assert_eq!(why(set("site", "cas")), "card_prefix_taken");
    // All of them move, and the first project takes another: CAS-1 is still there.
    let patch = CardPatch {
        project: Some("site".into()),
        ..CardPatch::default()
    };
    cards::update(app, &t.w.ana, "casa", &first.key, patch).unwrap();
    set("casa", "NEW").unwrap();
    assert_eq!(why(set("site", "CAS")), "card_prefix_taken");
    let taken = NewProject {
        card_prefix: Some("CAS".into()),
        ..named("Terceiro")
    };
    assert_eq!(
        why(projects::create(app, &t.w.root, "casa", taken)),
        "card_prefix_taken"
    );
    // One that never made a card is free again, and the project's own old one is its own.
    set("casa", "CAS").unwrap();
    assert_eq!(set("site", "NEW").unwrap(), "NEW");
    assert_eq!(t.card("casa", "three").key, "CAS-2");
    assert_eq!(t.card("site", "four").key, "NEW-2");
    // A prefix that begins like another one is another one.
    set("casa", "CA").unwrap();
    assert_eq!(why(set("site", "CAS")), "card_prefix_taken");
    // And the prefix has to be asked of one of them.
    assert_eq!(
        why(boards::card_prefix(app, &t.w.rui, "casa")),
        "which_project"
    );
    let set = boards::set_card_prefix(app, &t.w.root, "casa", "ZZ");
    assert_eq!(why(set), "which_project");
}

#[test]
fn new_projects_get_prefixes_of_their_own() {
    let w = World::new();
    let mut prefixes = Vec::new();
    for n in 0..6 {
        let new = NewProject {
            slug: Some(format!("casa{n}")),
            ..named("Casa")
        };
        let made = projects::create(&w.app, &w.root, "casa", new).unwrap();
        prefixes.push(made.card_prefix);
    }
    assert_eq!(
        prefixes,
        ["CASA", "CASA1", "CASA2", "CASA3", "CASA4", "CASA5"]
    );
    let short = |slug: &str| {
        let new = NewProject {
            slug: Some(slug.into()),
            ..named("x")
        };
        projects::create(&w.app, &w.root, "casa", new)
            .unwrap()
            .card_prefix
    };
    assert_eq!((short("ca"), short("ca-")), ("CA".into(), "CA2".into()));
}

#[test]
fn with_several_projects_nothing_is_guessed() {
    let t = Two::new();
    let (app, ana) = (&t.w.app, &t.w.ana);
    let made = cards::create(app, ana, "casa", card("where?"));
    let Err(Error::Project(Refusal::WhichProject { projects, boards })) = made else {
        panic!("{made:?}");
    };
    let slugs: Vec<_> = projects.iter().map(|project| &*project.slug).collect();
    assert_eq!(slugs, ["casa", "site"]);
    // Enough for a client that knows of no projects: any of these is a `board`.
    assert_eq!(boards.len(), 2);
    for board in &boards {
        let new = NewCard {
            board: Some(board.id.clone()),
            ..card("there")
        };
        assert_eq!(
            cards::create(app, ana, "casa", new).unwrap().project.slug,
            board.project
        );
    }
    // The id of a column says it as well.
    let site = boards::get_in(app, ana, "casa", Some("site"), None).unwrap();
    let new = NewCard {
        column: Some(site.columns[1].id.clone()),
        ..card("in a column")
    };
    let there = cards::create(app, ana, "casa", new).unwrap();
    assert_eq!(
        (&*there.project.slug, there.column.kind),
        ("site", Kind::Doing)
    );

    assert_eq!(
        why(wiki::create(app, ana, "casa", page("where?"))),
        "which_project"
    );
    assert_eq!(
        why(boards::create(app, &t.w.root, "casa", "Outro")),
        "which_project"
    );
    let next = ClaimRequest::default();
    assert_eq!(
        why(claims::claim(app, &t.bot.actor, "casa", next)),
        "which_project"
    );
    let next = ClaimRequest {
        project: Some("site".into()),
        ..ClaimRequest::default()
    };
    let claimed = claims::claim(app, &t.bot.actor, "casa", next)
        .unwrap()
        .unwrap();
    assert_eq!(claimed.project.slug, "site");
    assert_eq!(
        code(cards::create(
            app,
            ana,
            "casa",
            NewCard {
                project: Some("nope".into()),
                ..card("x")
            }
        )),
        "not_found"
    );

    // A board and a project that do not go together.
    let apart = NewCard {
        project: Some("casa".into()),
        board: Some(site.id.clone()),
        ..card("x")
    };
    assert_eq!(
        why(cards::create(app, ana, "casa", apart)),
        "of_another_project"
    );

    // Only one is left to choose from.
    t.card("casa", "y");
    let claimed = CardFilter {
        claimed: Some(true),
        ..CardFilter::default()
    };
    for key in t.keys(claimed) {
        claims::release(app, &t.bot.actor, "casa", &key).unwrap();
    }
    t.archive("site", true).unwrap();
    assert_eq!(
        cards::create(app, ana, "casa", card("here"))
            .unwrap()
            .project
            .slug,
        "casa"
    );
    assert_eq!(
        wiki::create(app, ana, "casa", page("here"))
            .unwrap()
            .project
            .slug,
        "casa"
    );
}

#[test]
fn a_name_of_several_boards_is_refused_with_their_ids() {
    let t = Two::new();
    let app = &t.w.app;
    let refused = boards::get(app, &t.w.rui, "casa", Some("board"));
    let Err(Error::Project(Refusal::WhichBoard(choices))) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(choices.len(), 2);
    for choice in &choices {
        let board = boards::get(app, &t.w.rui, "casa", Some(&choice.id)).unwrap();
        assert_eq!(board.project.slug, choice.project);
        let named = boards::get_in(app, &t.w.rui, "casa", Some(&choice.project), Some("Board"));
        assert_eq!(named.unwrap().id, choice.id);
    }
    let filter = CardFilter {
        board: Some("Board".into()),
        ..CardFilter::default()
    };
    assert_eq!(
        why(cards::list(app, &t.w.rui, "casa", &filter, &all())),
        "which_board"
    );
    // The same name twice in one project stays refused.
    let again = NewBoard {
        name: "BOARD".into(),
        project: Some("site".into()),
    };
    assert_eq!(
        why(boards::create(app, &t.w.root, "casa", again)),
        "board_name_taken"
    );

    // The one that is in use is meant, and with none in use nobody knows.
    t.archive("site", true).unwrap();
    let board = boards::get(app, &t.w.rui, "casa", Some("Board")).unwrap();
    assert_eq!(board.project.slug, "casa");
    let third = projects::create(app, &t.w.root, "casa", named("Terceiro")).unwrap();
    t.archive(&third.slug, true).unwrap();
    boards::rename(app, &t.w.root, "casa", "Board", "Único").unwrap();
    assert_eq!(
        why(boards::get(app, &t.w.rui, "casa", Some("Board"))),
        "which_board"
    );
}

#[test]
fn one_project_shows_nothing_of_another() {
    let t = Two::new();
    let app = &t.w.app;
    for project in ["casa", "site"] {
        let made = t.card(project, &format!("Card of {project}"));
        let page = t.page(project, &format!("Page of {project}"), "zebra");
        comments::create(
            app,
            &t.w.ana,
            "casa",
            &made.key,
            format!("giraffe {project}"),
        )
        .unwrap();
        for (owner, name) in [
            (Owner::Card(made.key.clone()), "on-card"),
            (Owner::Page(page.slug.clone()), "on-page"),
        ] {
            let upload = Upload::new(&format!("{name}-{project}.txt"), b"abc".to_vec()).unwrap();
            attachments::attach(app, &t.w.ana, "casa", &owner, &upload).unwrap();
        }
    }
    for (project, prefix) in [("casa", "CAS"), ("site", "SIT")] {
        assert_eq!(
            t.boards(Some(project), false),
            [(project.into(), "Board".into())]
        );
        let filter = |q: Option<&str>| CardFilter {
            project: Some(project.into()),
            q: q.map(Into::into),
            ..CardFilter::default()
        };
        assert_eq!(t.keys(filter(None)), [format!("{prefix}-1")]);
        assert_eq!(t.keys(filter(Some("giraffe"))), [format!("{prefix}-1")]);
        assert_eq!(t.tree(Some(project)), [format!("page-of-{project}")]);
        assert_eq!(
            t.slugs(Some(project), false),
            [format!("page-of-{project}")]
        );
        let titles = [format!("{prefix}-1 Card of {project}")];
        assert_eq!(t.found("giraffe", Some(project)), titles);
        assert_eq!(
            t.found("card", Some(project)),
            [titles[0].clone(), format!("on-card-{project}.txt"),]
        );
        assert_eq!(
            t.found("zebra", Some(project)),
            [format!("Page of {project}")]
        );
        let of = Of {
            owner: None,
            project: Some(project),
        };
        let files = attachments::list(app, &t.w.rui, "casa", of, &all()).unwrap();
        let names: Vec<_> = files.items.iter().map(|file| &*file.file.name).collect();
        assert_eq!(
            names,
            [
                format!("on-page-{project}.txt"),
                format!("on-card-{project}.txt")
            ]
        );
        let told = t.told(project);
        assert!(told.contains(&format!("Card of {project}")), "{told:?}");
        assert!(told.contains(&format!("Page of {project}")), "{told:?}");
    }
    // And without one, all of it, each saying where it is.
    assert_eq!(t.keys(CardFilter::default()), ["CAS-1", "SIT-1"]);
    assert_eq!(t.tree(None), ["page-of-casa", "page-of-site"]);
    assert_eq!(t.boards(None, false).len(), 2);
    assert_eq!(t.found("giraffe", None).len(), 2);
    assert_eq!(
        code(events::list(
            app,
            &t.w.rui,
            "casa",
            &Filter {
                project: Some("nope".into()),
                ..Filter::default()
            },
            &all()
        )),
        "not_found"
    );
}

/// The newest events are of another project, more of them than are looked through first.
#[test]
fn the_activity_of_a_quiet_project_is_found_and_goes_on_page_by_page() {
    let t = Two::new();
    for n in 0..5 {
        t.card("site", &format!("quiet {n}"));
    }
    let busy = t.card("casa", "busy");
    t.w.raw_of("casa")
        .execute(
            "WITH RECURSIVE n (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n WHERE n < 3000)
             INSERT INTO events (project_id, actor_kind, verb, subject_type, subject_id, payload, created_at)
             SELECT (SELECT workspace_id FROM meta), 'system', 'updated', 'card', ?1, '{}', 1 FROM n",
            [&busy.id],
        )
        .unwrap();
    let filter = Filter {
        project: Some("site".into()),
        ..Filter::default()
    };
    for list in [events::list, events::list_joined] {
        let (mut ids, mut cursor) = (Vec::new(), None);
        loop {
            let page = PageRequest {
                limit: Some(2),
                cursor,
            };
            let list = list(&t.w.app, &t.w.rui, "casa", &filter, &page).unwrap();
            ids.extend(list.items.iter().map(|event| event.id));
            cursor = list.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        // Its own creation, and that of each card.
        assert_eq!(ids.len(), 6);
        assert!(ids.is_sorted_by(|a, b| a > b));
    }
}

/// The first project has the workspace's id: what is told of the workspace is not of it, and takes no place among what is.
#[test]
fn the_first_project_s_activity_is_whole_whatever_is_told_of_the_workspace() {
    let t = Two::new();
    let titles: Vec<String> = (0..5).map(|n| format!("old {n}")).collect();
    for title in &titles {
        t.card("casa", title);
    }
    for n in 0..6 {
        let name = format!("Casa {n}");
        feedme::service::workspaces::rename(&t.w.app, &t.w.root, "casa", &name).unwrap();
    }
    let busy = t.card("site", "busy");
    t.w.raw_of("casa")
        .execute(
            "WITH RECURSIVE n (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n WHERE n < 3000)
             INSERT INTO events (project_id, actor_kind, verb, subject_type, subject_id, payload, created_at)
             SELECT (SELECT workspace_id FROM meta), 'system', 'updated', 'card', ?1, '{}', 1 FROM n",
            [&busy.id],
        )
        .unwrap();
    let filter = Filter {
        project: Some("casa".into()),
        ..Filter::default()
    };
    for list in [events::list, events::list_joined] {
        let (mut told, mut cursor) = (Vec::new(), None);
        loop {
            let page = PageRequest {
                limit: Some(2),
                cursor,
            };
            let list = list(&t.w.app, &t.w.rui, "casa", &filter, &page).unwrap();
            let events = list.items.iter();
            told.extend(events.map(|event| event.payload["title"].as_str().unwrap().to_owned()));
            cursor = list.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        told.reverse();
        assert_eq!(told, titles);
    }
}

#[test]
fn a_board_moves_with_its_cards_and_their_history() {
    let t = Two::new();
    let app = &t.w.app;
    let made = t.card("casa", "Travels");
    comments::create(app, &t.w.ana, "casa", &made.key, "giraffe".into()).unwrap();
    let root = &t.w.root;
    let board = made.board.id.clone();
    let to = |project: &str, name: Option<&str>| {
        boards::move_to(app, root, "casa", &board, project, name)
    };
    assert_eq!(why(to("site", None)), "only_board");
    let other = NewBoard {
        name: "Outro".into(),
        project: Some("casa".into()),
    };
    boards::create(app, root, "casa", other).unwrap();
    // Every project begins with a board of this name.
    assert_eq!(why(to("site", None)), "board_name_taken");
    let claim = ClaimRequest {
        card: Some(made.key.clone()),
        ..ClaimRequest::default()
    };
    claims::claim(app, &t.bot.actor, "casa", claim).unwrap();
    let moved = to("site", Some("Vindo")).unwrap();
    assert_eq!((&*moved.name, &*moved.project.slug), ("Vindo", "site"));

    let now = cards::get(app, &t.w.rui, "casa", &made.key).unwrap();
    assert_eq!(
        (&now.id, &now.key, &*now.project.slug),
        (&made.id, &made.key, "site")
    );
    assert!(now.claim.is_some(), "the claim goes on");
    claims::heartbeat(app, &t.bot.actor, "casa", &made.key, None).unwrap();
    let within = |project: &str| {
        t.keys(CardFilter {
            project: Some(project.into()),
            ..CardFilter::default()
        })
    };
    assert_eq!(
        (within("casa").len(), within("site")),
        (0, vec![made.key.clone()])
    );
    assert_eq!(
        (
            t.found("giraffe", Some("casa")).len(),
            t.found("giraffe", Some("site")).len()
        ),
        (0, 1)
    );
    assert!(t.told("site").contains(&"Travels".into()));
    assert!(!t.told("casa").contains(&"Travels".into()));
    // New cards there are the new project's.
    let new = NewCard {
        board: Some(board.clone()),
        ..card("next")
    };
    assert_eq!(
        cards::create(app, &t.w.ana, "casa", new).unwrap().key,
        "SIT-1"
    );
    // To where it is already: nothing happens.
    let before = events::latest_id(app, root, "casa").unwrap();
    to("site", None).unwrap();
    assert_eq!(events::latest_id(app, root, "casa").unwrap(), before);
}

/// To its own project is a rename, and refused as that is; to another, an archived board may need a new name.
#[test]
fn an_archived_board_is_not_renamed_by_moving_it_nowhere() {
    let t = Two::new();
    let (app, root) = (&t.w.app, &t.w.root);
    let new = NewBoard {
        name: "Away".into(),
        project: Some("casa".into()),
    };
    let board = boards::create(app, root, "casa", new).unwrap().id;
    boards::set_archived(app, root, "casa", &board, true).unwrap();
    let to =
        |project: &str, name: &str| boards::move_to(app, root, "casa", &board, project, Some(name));
    assert_eq!(
        why(boards::rename(app, root, "casa", &board, "New")),
        "board_archived"
    );
    assert_eq!(why(to("casa", "New")), "board_archived");
    // Nothing to change is no refusal.
    assert_eq!(to("casa", "Away").unwrap().name, "Away");
    let moved = to("site", "New").unwrap();
    assert_eq!((&*moved.name, &*moved.project.slug), ("New", "site"));
    assert!(moved.archived_at.is_some());
}

#[test]
fn a_card_moves_to_a_board_of_another_project() {
    let t = Two::new();
    let app = &t.w.app;
    let made = t.card("casa", "Travels");
    let to = |patch: CardPatch| cards::update(app, &t.w.ana, "casa", &made.key, patch);
    let project = |project: &str| CardPatch {
        project: Some(project.into()),
        ..CardPatch::default()
    };
    let doing = CardPatch {
        column: Some("Em andamento".into()),
        ..CardPatch::default()
    };
    let kind = to(doing).map(|card| card.column.kind);
    let kind = kind.unwrap_or(Kind::Todo);
    let moved = to(project("site")).unwrap();
    assert_eq!((&*moved.project.slug, &moved.key), ("site", &made.key));
    assert_eq!(moved.column.kind, kind, "to the column of the same kind");
    // It is there already.
    let version = moved.version;
    assert_eq!(to(project("site")).unwrap().version, version);
    let filter = Filter {
        subject_id: Some(made.id.clone()),
        ..Filter::default()
    };
    let last = events::list(app, &t.w.rui, "casa", &filter, &all())
        .unwrap()
        .items
        .remove(0);
    assert_eq!(last.verb, "moved");
    assert_eq!(last.payload["project"]["from"], "Casa");
    assert_eq!(last.payload["project"]["to"], "Site");

    let back = CardPatch {
        project: Some("casa".into()),
        board: Some("Board".into()),
        ..CardPatch::default()
    };
    assert_eq!(to(back).unwrap().project.slug, "casa");
    let ambiguous = CardPatch {
        board: Some("Board".into()),
        ..CardPatch::default()
    };
    assert_eq!(why(to(ambiguous)), "which_board");
    // Links between them need nothing.
    let there = t.card("site", "Waits");
    let waits = cards::add_blocker(app, &t.w.ana, "casa", &there.key, &made.key).unwrap();
    assert_eq!(waits.blocked_by[0].key, made.key);
    t.archive("site", true).unwrap();
    assert_eq!(why(to(project("site"))), "project_archived");
}

#[test]
fn the_id_of_a_column_says_which_board_a_card_goes_to() {
    let t = Two::new();
    let app = &t.w.app;
    let second = NewBoard {
        name: "Second".into(),
        project: Some("site".into()),
    };
    let second = boards::create(app, &t.w.root, "casa", second).unwrap();
    let made = t.card("casa", "Travels");
    let to = |project: &str| {
        let patch = CardPatch {
            project: Some(project.into()),
            column: Some(second.columns[2].id.clone()),
            ..CardPatch::default()
        };
        cards::update(app, &t.w.ana, "casa", &made.key, patch)
    };
    assert_eq!(why(to("casa")), "of_another_project");
    let moved = to("site").unwrap();
    assert_eq!(
        (&moved.board.id, moved.column.kind),
        (&second.id, Kind::Done)
    );
}

#[test]
fn a_page_moves_with_all_under_it_and_keeps_its_addresses() {
    let t = Two::new();
    let (app, ana) = (&t.w.app, &t.w.ana);
    let top = t.page("casa", "Top", "");
    let under = |parent: &str, title: &str| {
        let new = NewPage {
            parent: Some(parent.into()),
            ..page(title)
        };
        // Its parent says the project.
        wiki::create(app, ana, "casa", new).unwrap()
    };
    under("top", "Middle");
    under("middle", "Leaf");
    under("middle", "Old");
    wiki::archive(app, ana, "casa", "old").unwrap();
    wiki::rename(app, ana, "casa", "leaf", "blade").unwrap();
    let to = |page: &str, project: Option<&str>, parent: Option<&str>| {
        let to = Move {
            project: project.map(Into::into),
            parent: parent.map(Into::into),
            ..Move::default()
        };
        wiki::move_to(app, ana, "casa", page, to)
    };
    to("middle", Some("site"), None).unwrap();
    assert_eq!(t.slugs(Some("casa"), false), ["top"]);
    assert_eq!(t.slugs(Some("site"), false), ["blade", "middle"]);
    // What was archived under it went along, and comes back there.
    assert_eq!(t.slugs(Some("site"), true), ["old"]);
    wiki::unarchive(app, ana, "casa", "old").unwrap();
    assert_eq!(t.slugs(Some("site"), false), ["blade", "middle", "old"]);
    for name in ["leaf", "blade"] {
        let read = wiki::get(app, ana, "casa", name, View::Full).unwrap();
        assert_eq!(
            (&*read.info.slug, &*read.info.project.slug),
            ("blade", "site")
        );
    }
    // Under a page of another project, which says where it goes.
    assert_eq!(
        why(to("blade", Some("site"), Some("top"))),
        "of_another_project"
    );
    assert_eq!(to("blade", None, Some("top")).unwrap().project.slug, "casa");
    // At the top of the same project, nothing changes but the parent.
    let moved = to("blade", None, None).unwrap();
    assert_eq!((moved.parent, &*moved.project.slug), (None, "casa"));
    assert_eq!(t.tree(Some("casa")), ["top", "blade"]);
    assert_eq!(top.position, Some(0));
    let apart = NewPage {
        project: Some("site".into()),
        parent: Some("top".into()),
        ..page("x")
    };
    assert_eq!(
        why(wiki::create(app, ana, "casa", apart)),
        "of_another_project"
    );
}

#[test]
fn slugs_of_pages_are_the_workspaces_old_ones_too() {
    let t = Two::new();
    let (app, ana) = (&t.w.app, &t.w.ana);
    t.page("casa", "Deploy", "");
    assert_eq!(t.page("casa", "Deploy", "").slug, "deploy-2");
    assert_eq!(t.page("site", "Deploy", "").slug, "deploy-site");
    assert_eq!(t.page("site", "Deploy", "").slug, "deploy-site-2");
    wiki::rename(app, ana, "casa", "deploy", "release").unwrap();
    // Its old slug is still its own.
    for slug in ["deploy", "release"] {
        let new = NewPage {
            slug: Some(slug.into()),
            project: Some("site".into()),
            ..page("x")
        };
        assert_eq!(code(wiki::create(app, ana, "casa", new)), "conflict");
        let renamed = wiki::rename(app, ana, "casa", "deploy-site", slug);
        assert_eq!(code(renamed), "conflict");
    }
    assert_eq!(t.page("site", "Deploy", "").slug, "deploy-site-3");
    let long = "a".repeat(64);
    t.page("casa", &long, "");
    let other = t.page("site", &long, "").slug;
    assert!(other.ends_with("-site") && other.len() == 64, "{other}");
}

/// Everything that asks whether a board or a page is archived, one after the other.
#[test]
fn an_archived_project_takes_its_boards_and_pages_along_and_brings_back_just_those() {
    let t = Two::new();
    let (app, ana, bot) = (&t.w.app, &t.w.ana, &t.bot.actor);
    let made = t.card("site", "Zebra card");
    let here = t.card("casa", &format!("See {}", made.key));
    t.page("site", "Zebra", &format!("[[linked]] and {}", here.key));
    t.page("site", "Archived before", "");
    let linked = t.page("casa", "Linked", "[[zebra]]");
    let upload = Upload::new("zebra.txt", b"abc".to_vec()).unwrap();
    attachments::attach(app, ana, "casa", &Owner::Page("zebra".into()), &upload).unwrap();
    pages::link(app, ana, "casa", &here.key, "zebra").unwrap();
    wiki::archive(app, ana, "casa", "archived-before").unwrap();
    for name in ["Kept", "Old"] {
        let new = NewBoard {
            name: name.into(),
            project: Some("site".into()),
        };
        boards::create(app, bot, "casa", new).unwrap();
    }
    boards::set_archived(app, bot, "casa", "Old", true).unwrap();

    let state = || {
        let mentioned = mentions::of_card(app, ana, "casa", &here.key, &all())
            .unwrap()
            .items;
        let backlinks = wiki::backlinks(app, ana, "casa", "linked", &all())
            .unwrap()
            .items;
        let cited = wiki::linked_pages(app, ana, "casa", "[[zebra]]").unwrap();
        let filter = CardFilter {
            ready: Some(true),
            ..CardFilter::default()
        };
        format!(
            "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {} {} {} {} {:?}",
            t.boards(None, false),
            t.boards(None, true),
            t.tree(None),
            t.slugs(None, false),
            t.slugs(None, true),
            t.found("zebra", None),
            t.keys(CardFilter::default()),
            t.keys(filter),
            cards::count_available(app, bot, "casa").unwrap(),
            mentioned.len(),
            backlinks.len(),
            cited["zebra"].archived,
            wiki::top(app, ana, "casa", None, 9).unwrap().0,
        )
    };
    let before = state();
    let first = projects::create(app, bot, "casa", named("Terceiro")).unwrap();
    projects::update(
        app,
        bot,
        "casa",
        &first.id,
        ProjectPatch {
            archived: Some(true),
            ..ProjectPatch::default()
        },
    )
    .unwrap();
    let before = {
        // The third one's board is among the archived.
        let now = state();
        assert_ne!(now, before);
        now
    };

    // Not while somebody is at work there.
    let claim = |card: &str| ClaimRequest {
        card: Some(card.into()),
        ..ClaimRequest::default()
    };
    claims::claim(app, bot, "casa", claim(&made.key)).unwrap();
    let refused = t.archive("site", true).unwrap_err();
    assert!(
        matches!(&refused, Error::Project(Refusal::CardsClaimed(keys)) if *keys == [made.key.clone()]),
        "{refused:?}"
    );
    claims::release(app, bot, "casa", &made.key).unwrap();

    t.archive("site", true).unwrap();
    // Lists of boards, cards and pages; the tree; its count.
    assert_eq!(t.boards(None, false), [("casa".into(), "Board".into())]);
    assert_eq!(t.boards(Some("site"), true).len(), 3);
    assert_eq!(t.keys(CardFilter::default()), [here.key.as_str()]);
    assert_eq!(
        (t.tree(None), t.tree(Some("site")).len()),
        (vec!["linked".into()], 0)
    );
    assert_eq!(t.slugs(None, false), ["linked"]);
    assert_eq!(t.slugs(None, true), ["archived-before", "zebra"]);
    assert_eq!(wiki::top(app, ana, "casa", None, 9).unwrap().0, 1);
    // The search: cards are found, as those of an archived board are, and no page nor its file.
    // One that names it says so in its own text.
    assert_eq!(
        t.found("zebra", None),
        ["Linked".into(), format!("{} Zebra card", made.key)]
    );
    // Ready, counted, claimed.
    let card_there = cards::get(app, ana, "casa", &made.key).unwrap();
    assert!(!card_there.ready && card_there.board_archived);
    assert_eq!(cards::count_available(app, bot, "casa").unwrap(), 1);
    assert_eq!(
        why(claims::claim(app, bot, "casa", claim(&made.key))),
        "project_archived"
    );
    let next = ClaimRequest {
        board: Some(card_there.board.id.clone()),
        ..ClaimRequest::default()
    };
    assert!(claims::claim(app, bot, "casa", next).unwrap().is_none());
    // Links to its pages still open them, and say so. They link to nothing any more.
    let page_there = wiki::get(app, ana, "casa", "zebra", View::Full).unwrap();
    assert!(page_there.info.archived_at.is_some());
    assert!(wiki::linked_pages(app, ana, "casa", "[[zebra]]").unwrap()["zebra"].archived);
    assert!(cards::get(app, ana, "casa", &here.key).unwrap().pages[0].archived);
    assert!(
        wiki::backlinks(app, ana, "casa", &linked.slug, &all())
            .unwrap()
            .items
            .is_empty()
    );
    assert!(
        mentions::of_card(app, ana, "casa", &here.key, &all())
            .unwrap()
            .items
            .is_empty()
    );

    // Its pages are read, and not changed, one by one no more than all.
    let edit = wiki::Edit {
        base_version: 1,
        append: Some("x".into()),
        ..wiki::Edit::default()
    };
    assert_eq!(
        why(wiki::edit(app, ana, "casa", "zebra", edit)),
        "project_archived"
    );
    assert_eq!(
        why(wiki::rename(app, ana, "casa", "zebra", "x")),
        "project_archived"
    );
    assert_eq!(
        why(wiki::set_labels(app, ana, "casa", "zebra", &["x".into()])),
        "project_archived"
    );
    for page in ["zebra", "archived-before"] {
        assert_eq!(
            why(wiki::unarchive(app, ana, "casa", page)),
            "project_archived"
        );
    }
    assert_eq!(
        why(wiki::archive(app, ana, "casa", "zebra")),
        "project_archived"
    );
    let restore = wiki::Restore {
        base_version: 1,
        summary: None,
    };
    assert_eq!(
        why(wiki::restore(app, ana, "casa", "zebra", 1, restore)),
        "project_archived"
    );
    let away = Move {
        project: Some("casa".into()),
        ..Move::default()
    };
    assert_eq!(
        why(wiki::move_to(app, ana, "casa", "zebra", away)),
        "project_archived"
    );
    let under = NewPage {
        parent: Some("zebra".into()),
        ..page("x")
    };
    assert_eq!(
        why(wiki::create(app, ana, "casa", under)),
        "project_archived"
    );
    let upload = Upload::new("b.txt", b"abc".to_vec()).unwrap();
    let attached = attachments::attach(app, ana, "casa", &Owner::Page("zebra".into()), &upload);
    assert_eq!(why(attached), "project_archived");
    assert_eq!(
        why(pages::link(app, ana, "casa", &made.key, "zebra")),
        "project_archived"
    );
    // Nor its boards, and nothing goes into it.
    let kept = &boards::get_in(app, ana, "casa", Some("site"), Some("Kept"))
        .unwrap()
        .id;
    assert_eq!(
        why(boards::rename(app, bot, "casa", kept, "x")),
        "project_archived"
    );
    let out_of_it = boards::move_to(app, bot, "casa", kept, "casa", None);
    assert_eq!(why(out_of_it), "project_archived");
    for archived in [true, false] {
        assert_eq!(
            why(boards::set_archived(app, bot, "casa", kept, archived)),
            "project_archived"
        );
    }
    let new = || NewCard {
        project: Some("site".into()),
        ..card("x")
    };
    assert_eq!(
        why(cards::create(app, ana, "casa", new())),
        "project_archived"
    );
    let on_board = NewCard {
        board: Some(kept.clone()),
        ..card("x")
    };
    assert_eq!(
        why(cards::create(app, ana, "casa", on_board)),
        "project_archived"
    );
    assert_eq!(
        why(boards::create(
            app,
            bot,
            "casa",
            NewBoard {
                name: "x".into(),
                project: Some("site".into()),
            }
        )),
        "project_archived"
    );
    // As on an archived board, a card is talked about there, and may leave.
    comments::create(app, ana, "casa", &made.key, "why?".into()).unwrap();
    let leaves = t.card("casa", "x");
    let out = |card: &str, project: &str| {
        let patch = CardPatch {
            project: Some(project.into()),
            ..CardPatch::default()
        };
        cards::update(app, ana, "casa", card, patch)
    };
    assert_eq!(why(out(&leaves.key, "site")), "project_archived");
    assert_eq!(why(t.archive("casa", true)), "only_project");

    // Back, with what was archived before still archived.
    t.archive("site", false).unwrap();
    let archive = CardPatch {
        archived: Some(true),
        ..CardPatch::default()
    };
    cards::update(app, ana, "casa", &leaves.key, archive).unwrap();
    assert_eq!(state(), before);

    t.archive("site", true).unwrap();
    assert!(out(&made.key, "casa").unwrap().ready);
}

/// The first project has the workspace's id: what mistakes one for the other works as long as it is asked about that one.
#[test]
fn a_later_project_does_all_that_the_first_one_does() {
    let t = Two::new();
    let (app, ana, bot) = (&t.w.app, &t.w.ana, &t.bot.actor);
    t.archive("casa", true).unwrap();
    let made = cards::create(app, ana, "casa", card("one")).unwrap();
    assert_eq!((&*made.key, &*made.project.slug), ("SIT-1", "site"));
    boards::create(app, bot, "casa", "Outro").unwrap();
    assert_eq!(boards::card_prefix(app, ana, "casa").unwrap(), "SIT");
    boards::set_card_prefix(app, &t.w.root, "casa", "NEW").unwrap();
    assert_eq!(
        cards::create(app, ana, "casa", card("two")).unwrap().key,
        "NEW-2"
    );
    assert_eq!(t.keys(CardFilter::default()), ["SIT-1", "NEW-2"]);
    let (board, columns) = cards::overview(app, ana, "casa", None, 9).unwrap();
    assert_eq!((&*board.project.slug, columns[0].len()), ("site", 2));
    assert_eq!(cards::count_available(app, bot, "casa").unwrap(), 2);
    let claimed = claims::claim(app, bot, "casa", ClaimRequest::default()).unwrap();
    assert_eq!(claimed.unwrap().key, "SIT-1");
    assert_eq!(cards::held(app, bot, "casa").unwrap().len(), 1);
    assert_eq!(
        claims::complete(app, bot, "casa", "SIT-1")
            .unwrap()
            .column
            .kind,
        Kind::Done
    );
    for title in ["A", "B"] {
        wiki::create(app, ana, "casa", page(title)).unwrap();
    }
    let first = Move {
        position: Some(0),
        ..Move::default()
    };
    wiki::move_to(app, ana, "casa", "b", first).unwrap();
    assert_eq!(t.tree(None), ["b", "a"]);
    wiki::archive(app, ana, "casa", "b").unwrap();
    wiki::unarchive(app, ana, "casa", "b").unwrap();
    assert_eq!(t.tree(None), ["b", "a"]);
    boards::set_archived(app, bot, "casa", "Outro", true).unwrap();
    let last = boards::get_in(app, ana, "casa", Some("site"), None).unwrap();
    assert_eq!(
        why(boards::set_archived(app, bot, "casa", &last.id, true)),
        "only_board"
    );
    assert_eq!(why(t.archive("site", true)), "only_project");
}

#[test]
fn projects_of_one_workspace_are_nothing_to_another() {
    let t = Two::new();
    let app = &t.w.app;
    assert_eq!(
        code(projects::get(app, &t.w.root, "loja", &t.site.id)),
        "not_found"
    );
    let there = NewCard {
        project: Some(t.site.id.clone()),
        ..card("x")
    };
    assert_eq!(
        code(cards::create(app, &t.w.root, "loja", there)),
        "not_found"
    );
    // With its only one, nothing has to be said.
    let made: Card = cards::create(app, &t.w.root, "loja", card("x")).unwrap();
    assert!(made.project.alone);
    let _: &Actor = &t.w.root;
}
