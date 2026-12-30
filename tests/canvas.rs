//! Canvases, their frames and what is said on them: who may do what, what is recorded, what is refused, and the API.

mod common;

use common::World;
use feedme::page::PageRequest;
use feedme::service::board::cards::{self, NewCard};
use feedme::service::board::mentions::{self, Mention};
use feedme::service::board::{comments as card_comments, frames as links};
use feedme::service::canvas::comments::{self, CommentPatch, NewComment, State, Thread};
use feedme::service::canvas::frames::{self, Frame, FramePatch, NewFrame};
use feedme::service::canvas::versions::{self, Publish};
use feedme::service::canvas::{
    self, Canvas, CanvasPatch, Filter, Kind, MAX_BODY, NewCanvas, Refusal,
};
use feedme::service::events::{self, Event};
use feedme::service::projects::{self, NewProject, ProjectPatch};
use feedme::service::wiki::{Replace, Restore};
use feedme::service::{Actor, Role, search};
use feedme::{App, Error, Result};
use serde_json::{Value, json};

fn code<T>(result: Result<T>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(error) => error.code(),
    }
}

/// The name of a refusal of this module.
fn refusal<T: std::fmt::Debug>(result: Result<T>) -> &'static str {
    match result.unwrap_err() {
        Error::Canvas(refusal) => refusal.name(),
        other => panic!("{other:?}"),
    }
}

fn canvas(w: &World, name: &str) -> Canvas {
    let new = NewCanvas {
        name: name.into(),
        ..NewCanvas::default()
    };
    canvas::create(&w.app, &w.root, "casa", new).unwrap()
}

fn new(title: &str, body: &str) -> NewFrame {
    NewFrame {
        title: title.into(),
        body: body.into(),
        ..NewFrame::default()
    }
}

fn frame(w: &World, canvas: &str, title: &str) -> Frame {
    let new = new(title, "<p>one</p>");
    frames::create(&w.app, &w.root, "casa", canvas, new).unwrap()
}

fn publish(app: &App, frame: &str, base_version: i64, body: &str) -> Result<Frame> {
    let new = Publish {
        base_version,
        body: Some(body.into()),
        ..Publish::default()
    };
    versions::publish(app, &Actor::System, "casa", frame, new)
}

fn say(w: &World, actor: &Actor, frame: &str, new: NewComment) -> Result<Thread> {
    comments::create(&w.app, actor, "casa", frame, new)
}

fn said(body: &str) -> NewComment {
    NewComment {
        body: body.into(),
        ..NewComment::default()
    }
}

fn resolve(w: &World, actor: &Actor, frame: &str, id: &str, resolved: bool) -> Result<Thread> {
    let patch = CommentPatch {
        resolved: Some(resolved),
        body: None,
    };
    comments::update(&w.app, actor, "casa", frame, id, patch)
}

fn archived(archived: bool) -> FramePatch {
    FramePatch {
        archived: Some(archived),
        ..FramePatch::default()
    }
}

fn archive_canvas(w: &World, canvas: &str, archived: bool) -> Result<Canvas> {
    let patch = CanvasPatch {
        archived: Some(archived),
        ..CanvasPatch::default()
    };
    canvas::update(&w.app, &w.root, "casa", canvas, patch)
}

/// Everything that a stream would tell of a subject, oldest first.
fn told(w: &World, subject: &str) -> Vec<Event> {
    let mut events = events::since(&w.app, &w.rui, "casa", 0, 1000).unwrap();
    events.retain(|event| event.subject.id == subject);
    events
}

fn verbs(events: &[Event]) -> Vec<&str> {
    events.iter().map(|event| event.verb.as_str()).collect()
}

fn listed(w: &World, subject: Option<&str>) -> Vec<Event> {
    let filter = events::Filter {
        subject_id: subject.map(str::to_owned),
        ..events::Filter::default()
    };
    let page = PageRequest::default();
    let list = events::list(&w.app, &w.rui, "casa", &filter, &page);
    let mut events = list.unwrap().items;
    events.reverse();
    events
}

fn open_frames(w: &World, canvas: &str) -> Vec<String> {
    let list = frames::list(
        &w.app,
        &w.rui,
        "casa",
        canvas,
        false,
        &PageRequest::default(),
    );
    let frames = list.unwrap().items.into_iter();
    frames.map(|frame| frame.title).collect()
}

#[test]
fn viewers_read_members_change_and_strangers_see_nothing() {
    let w = World::new();
    let app = &w.app;
    let there = canvas(&w, "Home");
    let on = frame(&w, "home", "Login").id;
    let comment = say(&w, &w.root, &on, said("Hm")).unwrap().comment.id;
    let card = NewCard {
        title: "Card".into(),
        ..NewCard::default()
    };
    cards::create(app, &w.root, "casa", card).unwrap();

    let page = PageRequest::default();
    let reads = |actor: &Actor| {
        [
            code(canvas::list(app, actor, "casa", &Filter::default(), &page)),
            code(canvas::get(app, actor, "casa", &there.id)),
            code(frames::list(app, actor, "casa", "home", false, &page)),
            code(frames::get(app, actor, "casa", &on, true)),
            code(versions::versions(app, actor, "casa", &on, &page)),
            code(versions::version(app, actor, "casa", &on, 1)),
            code(comments::list(app, actor, "casa", &on, None, &page)),
        ]
    };
    let writes = |actor: &Actor| {
        let named = NewCanvas {
            name: "Other".into(),
            ..NewCanvas::default()
        };
        let renamed = CanvasPatch {
            name: Some("Home".into()),
            ..CanvasPatch::default()
        };
        let moved = FramePatch {
            x: Some(5),
            ..FramePatch::default()
        };
        let same = Publish {
            base_version: 1,
            body: Some("<p>one</p>".into()),
            ..Publish::default()
        };
        let back = Restore {
            base_version: 1,
            summary: None,
        };
        [
            code(canvas::create(app, actor, "casa", named)),
            code(canvas::update(app, actor, "casa", "home", renamed)),
            code(frames::create(app, actor, "casa", "home", new("New", "x"))),
            code(frames::update(app, actor, "casa", &on, moved)),
            code(versions::publish(app, actor, "casa", &on, same)),
            code(versions::restore(app, actor, "casa", &on, 1, back)),
            code(say(&w, actor, &on, said("Hm"))),
            code(resolve(&w, actor, &on, &comment, false)),
            code(links::link(app, actor, "casa", "CAS-1", &on)),
            code(links::unlink(app, actor, "casa", "CAS-1", &on)),
        ]
    };
    let viewer = w.agent("casa", "viewer", Role::Viewer).actor;
    let member = w.agent("casa", "member", Role::Member).actor;
    let stranger = w.agent("loja", "stranger", Role::Admin).actor;
    for actor in [&w.rui, &viewer] {
        assert_eq!(reads(actor), ["ok"; 7]);
        assert_eq!(writes(actor), ["forbidden"; 10]);
    }
    for actor in [&w.outsider, &stranger] {
        assert_eq!(reads(actor), ["not_found"; 7]);
        assert_eq!(writes(actor), ["not_found"; 10]);
    }
    // People too: whoever is a member moves things and comments.
    for actor in [&w.ana, &member] {
        assert_eq!(reads(actor), ["ok"; 7]);
        assert_eq!(writes(actor), ["ok"; 10]);
    }
}

#[test]
fn a_canvas_has_a_slug_that_no_other_has() {
    let w = World::new();
    let slug = |name: &str| canvas(&w, name).slug;
    assert_eq!(slug("Início do app"), "inicio-do-app");
    assert_eq!(slug("Início do app"), "inicio-do-app-2");
    assert_eq!(slug("設計"), "設計");
    assert_eq!(slug("🎨"), "canvas");
    let long = "a".repeat(60);
    assert_eq!(slug(&long).len(), 58);
    assert_eq!(slug(&long).len(), 60);
    let with = |slug: &str| {
        let new = NewCanvas {
            name: "x".into(),
            slug: Some(slug.into()),
            project: None,
        };
        canvas::create(&w.app, &w.root, "casa", new)
    };
    assert_eq!(refusal(with("inicio-do-app")), "canvas_slug_taken");
    for wrong in ["", "Not One", "0197a1b2-0000-7000-8000-000000000000"] {
        assert_eq!(code(with(wrong)), "invalid", "{wrong}");
    }

    let rename = |canvas: &str, name: Option<&str>, slug: Option<&str>| {
        let patch = CanvasPatch {
            name: name.map(str::to_owned),
            slug: slug.map(str::to_owned),
            archived: None,
        };
        canvas::update(&w.app, &w.ana, "casa", canvas, patch)
    };
    let renamed = rename("inicio-do-app", Some("Start"), Some("start")).unwrap();
    assert_eq!((&*renamed.name, &*renamed.slug), ("Start", "start"));
    // The same again tells nobody anything.
    rename("start", Some("Start"), Some("start")).unwrap();
    assert_eq!(
        refusal(rename("start", None, Some("canvas"))),
        "canvas_slug_taken"
    );
    assert_eq!(code(rename("inicio-do-app", Some("x"), None)), "not_found");
    assert_eq!(code(rename("start", None, None)), "bad_request");
    let events = told(&w, &renamed.id);
    assert_eq!(verbs(&events), ["created", "renamed", "slug_changed"]);
    assert_eq!(
        events[1].payload,
        json!({ "from": "Início do app", "name": "Start" })
    );
    let slugs = json!({ "name": "Start", "from": "inicio-do-app", "to": "start" });
    assert_eq!(events[2].payload, slugs);
}

#[test]
fn a_canvas_is_in_a_project_as_a_page_is() {
    let w = World::new();
    let app = &w.app;
    canvas(&w, "First");
    let site = NewProject {
        name: "Site".into(),
        ..NewProject::default()
    };
    projects::create(app, &w.root, "casa", site).unwrap();
    let make = |project: Option<&str>| {
        let new = NewCanvas {
            name: "Second".into(),
            slug: None,
            project: project.map(str::to_owned),
        };
        canvas::create(app, &w.root, "casa", new)
    };
    // With several, nobody guesses.
    assert!(matches!(
        make(None),
        Err(Error::Project(projects::Refusal::WhichProject { .. }))
    ));
    let second = make(Some("site")).unwrap();
    assert_eq!(second.project.slug, "site");
    let on = frame(&w, "second", "Home");
    assert_eq!(on.project.slug, "site");
    say(&w, &w.ana, &on.id, said("shared words")).unwrap();

    let list = |project: Option<&str>, archived| -> Vec<String> {
        let filter = Filter {
            project: project.map(str::to_owned),
            archived,
        };
        let list = canvas::list(app, &w.rui, "casa", &filter, &PageRequest::default());
        let canvases = list.unwrap().items.into_iter();
        canvases.map(|canvas| canvas.slug).collect()
    };
    assert_eq!(list(None, false), ["second", "first"]);
    assert_eq!(list(Some("site"), false), ["second"]);
    assert_eq!(list(Some("casa"), false), ["first"]);
    let about = |project: &str| {
        let filter = events::Filter {
            project: Some(project.into()),
            ..events::Filter::default()
        };
        let list = events::list(app, &w.rui, "casa", &filter, &PageRequest::default()).unwrap();
        let kinds = list.items.into_iter().map(|event| event.subject.kind);
        kinds.collect::<Vec<_>>()
    };
    assert_eq!(about("site"), ["frame", "frame", "canvas", "project"]);
    assert_eq!(about("casa")[0], "canvas");
    let narrow = |project| search::Narrow {
        kind: None,
        project: Some(project),
    };
    let found = |project| {
        let page = PageRequest::default();
        let hits = search::search(app, &w.rui, "casa", "shared", narrow(project), &page);
        hits.unwrap().items.len()
    };
    assert_eq!((found("site"), found("casa")), (1, 0));

    // Archived with its project, and back with it.
    let archive = |archived| {
        let patch = ProjectPatch {
            archived: Some(archived),
            ..ProjectPatch::default()
        };
        projects::update(app, &w.root, "casa", "site", patch).unwrap();
    };
    archive(true);
    assert_eq!(list(None, false), ["first"]);
    assert_eq!(list(None, true), ["second"]);
    assert_eq!(found("site"), 0);
    assert!(matches!(
        publish(app, &on.id, 1, "<p>two</p>"),
        Err(Error::Project(projects::Refusal::Archived(_)))
    ));
    let to_archived = make(Some("site"));
    assert!(matches!(
        to_archived,
        Err(Error::Project(projects::Refusal::Archived(_)))
    ));
    archive(false);
    assert_eq!(list(None, false), ["second", "first"]);
    assert_eq!(found("site"), 1);
}

#[test]
fn frames_go_side_by_side_unless_somebody_says_where() {
    let w = World::new();
    canvas(&w, "Home");
    let first = frame(&w, "home", "One");
    let second = frame(&w, "home", "Two");
    let area = |frame: &Frame| {
        (
            frame.area.x,
            frame.area.y,
            frame.area.width,
            frame.area.height,
        )
    };
    assert_eq!(area(&first), (0, 0, 1280, 800));
    assert_eq!(area(&second), (1360, 0, 1280, 800));
    let make = |x, y, width, height| {
        let new = NewFrame {
            x,
            y,
            width,
            height,
            ..new("Three", "x")
        };
        frames::create(&w.app, &w.ana, "casa", "home", new)
    };
    let third = make(Some(-50), Some(-900), Some(400), Some(300)).unwrap();
    assert_eq!(area(&third), (-50, -900, 400, 300));
    assert_eq!(code(make(Some(1), None, None, None)), "bad_request");
    for (width, height) in [(0, 100), (100, 10_001), (-5, 100)] {
        let refused = make(None, None, Some(width), Some(height));
        assert_eq!(code(refused), "invalid");
    }
    assert_eq!(code(make(Some(i64::MAX), Some(0), None, None)), "invalid");
}

#[test]
fn moving_is_told_to_who_watches_and_not_in_the_feed() {
    let w = World::new();
    canvas(&w, "Home");
    let on = frame(&w, "home", "Login");
    let update = |patch: FramePatch| frames::update(&w.app, &w.ana, "casa", &on.id, patch);
    let to = |x: Option<i64>, width: Option<i64>| FramePatch {
        x,
        width,
        ..FramePatch::default()
    };
    let before = listed(&w, None).len();
    let moved = update(to(Some(40), None)).unwrap();
    assert_eq!(
        (moved.area.x, moved.area.width, moved.version),
        (40, 1280, 1)
    );
    update(to(None, Some(600))).unwrap();
    // To where it is.
    update(to(Some(40), Some(600))).unwrap();

    let events = told(&w, &on.id);
    assert_eq!(verbs(&events), ["created", "placed", "placed"]);
    let size = |x, width| json!({ "x": x, "y": 0, "width": width, "height": 800 });
    assert_eq!(events[2].payload["from"], size(40, 1280));
    assert_eq!(events[2].payload["to"], size(40, 600));
    assert_eq!(listed(&w, None).len(), before);
    assert_eq!(verbs(&listed(&w, Some(&on.id))), ["created"]);

    // A title is worth telling, together with a move or alone.
    let both = FramePatch {
        title: Some("Sign in".into()),
        ..to(Some(0), None)
    };
    assert_eq!(update(both).unwrap().title, "Sign in");
    assert_eq!(verbs(&listed(&w, Some(&on.id))), ["created", "renamed"]);
    assert_eq!(code(update(FramePatch::default())), "bad_request");
    let mixed = FramePatch {
        x: Some(1),
        ..archived(true)
    };
    assert_eq!(code(update(mixed)), "bad_request");
    assert_eq!(code(update(to(None, Some(1)))), "invalid");
}

#[test]
fn a_version_is_published_on_the_one_that_was_read() {
    let w = World::new();
    let app = &w.app;
    canvas(&w, "Home");
    let on = frame(&w, "home", "Login").id;
    let second = publish(app, &on, 1, "<p>two</p>\r\n<b>x</b>").unwrap();
    assert_eq!((second.version, second.size), (2, 19));
    assert!(matches!(
        publish(app, &on, 1, "<p>late</p>"),
        Err(Error::Stale {
            base: 1,
            current: 2
        })
    ));
    // The same again is no version.
    assert_eq!(
        publish(app, &on, 2, "<p>two</p>\n<b>x</b>")
            .unwrap()
            .version,
        2
    );

    let change = |old: &str, new: &str, summary: Option<&str>| {
        let new = Publish {
            base_version: 2,
            body: None,
            replace: Some(Replace {
                old: old.into(),
                new: new.into(),
            }),
            summary: summary.map(str::to_owned),
        };
        versions::publish(app, &w.root, "casa", &on, new)
    };
    assert_eq!(code(change("nowhere", "x", None)), "invalid");
    assert_eq!(code(change("p>", "x", None)), "invalid");
    change("two", "three", Some("Counted on")).unwrap();
    let neither = Publish {
        base_version: 3,
        ..Publish::default()
    };
    let neither = versions::publish(app, &w.root, "casa", &on, neither);
    assert_eq!(code(neither), "bad_request");

    let back = |version, base_version| {
        let how = Restore {
            base_version,
            summary: None,
        };
        versions::restore(app, &w.root, "casa", &on, version, how)
    };
    assert_eq!(code(back(9, 3)), "not_found");
    assert_eq!(code(back(1, 2)), "conflict");
    assert_eq!(back(1, 3).unwrap().version, 4);
    assert_eq!(back(1, 4).unwrap().version, 4);

    let read = frames::get(app, &w.rui, "casa", &on, true).unwrap();
    assert_eq!(read.body.as_deref(), Some("<p>one</p>"));
    let read = frames::get(app, &w.rui, "casa", &on, false).unwrap();
    assert_eq!(read.body, None);
    let old = versions::version(app, &w.rui, "casa", &on, 3).unwrap();
    assert_eq!(old.body, "<p>three</p>\n<b>x</b>");
    assert_eq!(old.info.summary.as_deref(), Some("Counted on"));
    let all = versions::versions(app, &w.rui, "casa", &on, &PageRequest::default());
    let all: Vec<_> = all.unwrap().items;
    let numbers: Vec<_> = all.iter().map(|v| (v.version, v.restored_from)).collect();
    assert_eq!(numbers, [(4, Some(1)), (3, None), (2, None), (1, None)]);

    let events = told(&w, &on);
    assert_eq!(
        verbs(&events),
        ["created", "published", "published", "restored"]
    );
    assert_eq!(events[2].payload["version"], 3);
    assert_eq!(events[2].payload["summary"], "Counted on");
    assert_eq!(events[2].payload["canvas"]["slug"], "home");
    assert_eq!(events[3].payload["restored_from"], 1);
}

#[test]
fn what_is_no_frame_is_refused() {
    let w = World::new();
    canvas(&w, "Home");
    let make = |kind, body: String| {
        let new = NewFrame {
            kind,
            ..new("x", &body)
        };
        frames::create(&w.app, &w.root, "casa", "home", new)
    };
    assert_eq!(code(make(Kind::Html, " \n".into())), "invalid");
    assert_eq!(refusal(make(Kind::Svg, "<p>".into())), "not_svg");
    let chart = make(Kind::Svg, "<svg><text>x</text></svg>".into()).unwrap();
    assert_eq!(
        refusal(publish(&w.app, &chart.id, 1, "<p>no</p>")),
        "not_svg"
    );
    let large = make(Kind::Html, "é".repeat(MAX_BODY / 2)).unwrap();
    assert_eq!(large.size, MAX_BODY as i64);
    let larger = make(Kind::Html, "é".repeat(MAX_BODY / 2) + "x");
    assert_eq!(refusal(larger), "frame_too_large");
    assert_eq!(
        code(frames::create(
            &w.app,
            &w.root,
            "casa",
            "nowhere",
            new("x", "x")
        )),
        "not_found"
    );
}

/// Room for `max` bytes of frames.
fn limited(w: &World, max: u64) -> App {
    let config = feedme::Config {
        max_canvases_total: max,
        ..common::config(&w.dir)
    };
    App::open(config).unwrap()
}

#[test]
fn versions_and_workspaces_have_a_most_that_they_take() {
    let w = World::new();
    canvas(&w, "Home");
    let on = frame(&w, "home", "Large").id;
    // A script, so that what is tried is the size and not the search.
    let body = |n: i64| format!("<script>{n}{}", "x".repeat(MAX_BODY - 20));
    for version in 1..20 {
        publish(&w.app, &on, version, &body(version)).unwrap();
    }
    publish(&w.app, &on, 20, &body(20)).unwrap();
    assert_eq!(
        refusal(publish(&w.app, &on, 21, &body(21))),
        "frame_history_full"
    );
    // A small one still fits, and so does another frame.
    publish(&w.app, &on, 21, "<p>small</p>").unwrap();
    let other = frame(&w, "home", "Other").id;

    let used = 20 * (MAX_BODY as u64);
    let app = limited(&w, used);
    match publish(&app, &other, 1, &body(1)).unwrap_err() {
        Error::Canvas(Refusal::WorkspaceFull { most, .. }) => assert_eq!(most, used),
        other => panic!("{other:?}"),
    }
    // Nothing of what was refused is left.
    let now = frames::get(&w.app, &w.rui, "casa", &other, true).unwrap();
    assert_eq!(
        (now.frame.version, now.body.as_deref()),
        (1, Some("<p>one</p>"))
    );
}

#[test]
fn a_canvas_has_only_so_many_frames() {
    let w = World::new();
    canvas(&w, "Home");
    let mut last = String::new();
    for n in 0..canvas::MOST_FRAMES {
        last = frame(&w, "home", &n.to_string()).id;
    }
    let one_more = || frames::create(&w.app, &w.root, "casa", "home", new("x", "x"));
    assert_eq!(refusal(one_more()), "too_many_frames");
    let archive = |to| frames::update(&w.app, &w.root, "casa", &last, archived(to));
    archive(true).unwrap();
    one_more().unwrap();
    assert_eq!(refusal(archive(false)), "too_many_frames");
}

#[test]
fn what_is_archived_is_kept_and_does_not_change() {
    let w = World::new();
    let app = &w.app;
    canvas(&w, "Home");
    let (kept, away) = (frame(&w, "home", "Kept"), frame(&w, "home", "Away"));
    let comment = say(&w, &w.ana, &away.id, said("Hm")).unwrap().comment.id;
    let set = |to| frames::update(app, &w.ana, "casa", &away.id, archived(to));
    set(true).unwrap();
    set(true).unwrap();
    assert_eq!(open_frames(&w, "home"), ["Kept"]);
    assert_eq!(
        canvas::get(app, &w.rui, "casa", "home")
            .unwrap()
            .open_comments,
        0
    );
    for refused in [
        refusal(publish(app, &away.id, 1, "x")),
        refusal(say(&w, &w.ana, &away.id, said("x"))),
        refusal(resolve(&w, &w.ana, &away.id, &comment, true)),
    ] {
        assert_eq!(refused, "frame_archived");
    }
    archive_canvas(&w, "home", true).unwrap();
    assert_eq!(refusal(publish(app, &kept.id, 1, "x")), "canvas_archived");
    let onto = frames::create(app, &w.root, "casa", "home", new("x", "x"));
    assert_eq!(refusal(onto), "canvas_archived");
    let now = frames::get(app, &w.rui, "casa", &kept.id, true).unwrap();
    assert!(now.frame.archived_at.is_some() && now.body.is_some());
    // Not by itself.
    assert_eq!(refusal(set(false)), "canvas_archived");
    // What comes back is what was there.
    archive_canvas(&w, "home", false).unwrap();
    assert_eq!(open_frames(&w, "home"), ["Kept"]);
    set(false).unwrap();
    assert_eq!(open_frames(&w, "home"), ["Kept", "Away"]);
    assert_eq!(
        verbs(&told(&w, &away.id)),
        ["created", "commented", "archived", "unarchived"]
    );
    assert_eq!(
        verbs(&told(&w, &kept.canvas.id)),
        ["created", "archived", "unarchived"]
    );
}

#[test]
fn a_comment_is_answered_and_resolved() {
    let w = World::new();
    canvas(&w, "Home");
    let on = frame(&w, "home", "Login").id;
    publish(&w.app, &on, 1, "<p>two</p>").unwrap();
    let bot = w.agent("casa", "bot", Role::Member).actor;
    let at = |x, y| NewComment {
        x,
        y,
        ..said("Too **small**")
    };
    let first = say(&w, &w.ana, &on, at(Some(0.25), Some(1.0))).unwrap();
    let id = &first.comment.id;
    assert_eq!(
        (first.x, first.y, first.comment.version),
        (Some(0.25), Some(1.0), 2)
    );
    for wrong in [at(Some(1.01), Some(0.0)), at(Some(0.0), Some(-0.1))] {
        assert_eq!(code(say(&w, &w.ana, &on, wrong)), "invalid");
    }
    assert_eq!(
        code(say(&w, &w.ana, &on, at(Some(0.5), None))),
        "bad_request"
    );
    assert_eq!(code(say(&w, &w.ana, &on, said("  "))), "invalid");
    let of = |version| NewComment {
        version: Some(version),
        ..said("About the first")
    };
    for wrong in [0, 3] {
        assert_eq!(code(say(&w, &w.ana, &on, of(wrong))), "not_found");
    }
    say(&w, &w.ana, &on, of(1)).unwrap();

    let answer = |to: &str, resolve| NewComment {
        reply_to: Some(to.into()),
        resolve,
        ..said("Larger now")
    };
    let answered = say(&w, &bot, &on, answer(id, false)).unwrap();
    assert_eq!((&answered.comment.id, answered.replies.len()), (id, 1));
    assert!(answered.resolved_at.is_none());
    // To an answer is to what it answers.
    let reply = answered.replies[0].id.clone();
    let done = say(&w, &bot, &on, answer(&reply, true)).unwrap();
    assert_eq!((&done.comment.id, done.replies.len()), (id, 2));
    // The number is its place among all of them, for good: neither an answer nor what is resolved changes one.
    let all = comments::list(&w.app, &w.rui, "casa", &on, None, &PageRequest::default()).unwrap();
    let numbers: Vec<i64> = all.items.iter().map(|thread| thread.number).collect();
    assert_eq!(numbers, (1..=numbers.len() as i64).collect::<Vec<_>>());
    assert_eq!((done.number, &all.items[0].comment.id), (1, id));
    let open = Some(comments::State::Open);
    let next = PageRequest {
        limit: Some(1),
        ..PageRequest::default()
    };
    let open = comments::list(&w.app, &w.rui, "casa", &on, open, &next).unwrap();
    assert_eq!(open.items[0].number, 2);
    let marks = comments::marks(&w.app, &w.rui, "casa", &[&on]).unwrap();
    for thread in &all.items {
        let mark = marks.iter().find(|mark| mark.id == thread.comment.id);
        assert_eq!(mark.unwrap().number, thread.number);
    }
    let json = serde_json::to_value(&done).unwrap();
    assert_eq!(json["number"], 1);
    assert!(json["replies"][0].get("number").is_none());
    assert_eq!(done.resolved_by.unwrap().name, "bot");
    let pointed = NewComment {
        x: Some(0.0),
        y: Some(0.0),
        ..answer(id, false)
    };
    assert_eq!(code(say(&w, &bot, &on, pointed)), "bad_request");
    let nothing_to_resolve = NewComment {
        resolve: true,
        ..said("x")
    };
    assert_eq!(code(say(&w, &bot, &on, nothing_to_resolve)), "bad_request");

    let count = |state| {
        let page = PageRequest::default();
        let list = comments::list(&w.app, &w.rui, "casa", &on, state, &page).unwrap();
        list.items.len()
    };
    let states = || [Some(State::Open), Some(State::Resolved), None].map(count);
    assert_eq!(states(), [1, 1, 2]);
    resolve(&w, &w.ana, &on, id, true).unwrap();
    resolve(&w, &w.ana, &on, &reply, false).unwrap();
    assert_eq!(states(), [2, 0, 2]);
    assert_eq!(
        verbs(&told(&w, &on))[2..],
        [
            "commented",
            "commented",
            "commented",
            "commented",
            "comment_resolved",
            "comment_reopened"
        ]
    );

    // Only its author changes what it says.
    let edit = |actor: &Actor, comment: &str, body: &str| {
        let patch = CommentPatch {
            body: Some(body.into()),
            resolved: None,
        };
        comments::update(&w.app, actor, "casa", &on, comment, patch)
    };
    assert_eq!(code(edit(&bot, id, "x")), "forbidden");
    assert_eq!(code(edit(&w.ana, &reply, "x")), "forbidden");
    let edited = edit(&bot, &reply, "Much larger").unwrap();
    assert_eq!(edited.replies[0].body, "Much larger");
    assert!(edited.replies[0].edited_at.is_some() && edited.comment.edited_at.is_none());
    // Of another frame.
    let other = frame(&w, "home", "Other").id;
    assert_eq!(code(resolve(&w, &w.ana, &other, id, true)), "not_found");
    assert_eq!(
        code(say(&w, &w.ana, &other, answer(id, false))),
        "not_found"
    );
}

#[test]
fn a_comment_has_only_so_many_answers() {
    let w = World::new();
    canvas(&w, "Home");
    let on = frame(&w, "home", "Login").id;
    let id = say(&w, &w.ana, &on, said("Hm")).unwrap().comment.id;
    let answer = || NewComment {
        reply_to: Some(id.clone()),
        ..said("x")
    };
    for _ in 0..canvas::MOST_REPLIES {
        say(&w, &w.ana, &on, answer()).unwrap();
    }
    assert_eq!(refusal(say(&w, &w.ana, &on, answer())), "too_many_replies");
}

#[test]
fn a_comment_on_a_frame_mentions_cards_as_one_on_a_card_does() {
    let w = World::new();
    let app = &w.app;
    let card = NewCard {
        title: "Card".into(),
        ..NewCard::default()
    };
    let card = cards::create(app, &w.root, "casa", card).unwrap();
    canvas(&w, "Home");
    let on = frame(&w, "home", "Login");
    let there = say(&w, &w.ana, &on.id, said("As in CAS-1")).unwrap();
    card_comments::create(app, &w.ana, "casa", "CAS-1", "CAS-1".into()).unwrap();
    let mentions = || {
        let page = PageRequest::default();
        let list = mentions::of_card(app, &w.rui, "casa", "CAS-1", &page);
        list.unwrap().items
    };
    match &mentions()[..] {
        [Mention::Frame { frame, comment_id }] => {
            assert_eq!((&frame.id, &*frame.canvas), (&on.id, "home"));
            assert_eq!(comment_id, &there.comment.id);
        }
        other => panic!("{other:?}"),
    }
    let told = told(&w, &card.id);
    assert_eq!(verbs(&told), ["created", "mentioned", "commented"]);
    let place = json!({ "kind": "frame", "id": on.id, "title": "Login", "canvas": "home" });
    assert_eq!(told[1].payload["in"], place);
    archive_canvas(&w, "home", true).unwrap();
    assert!(mentions().is_empty());
}

#[test]
fn frames_are_linked_to_cards_on_purpose() {
    let w = World::new();
    let app = &w.app;
    let card = NewCard {
        title: "Card".into(),
        ..NewCard::default()
    };
    let card = cards::create(app, &w.root, "casa", card).unwrap();
    canvas(&w, "Home");
    let with = |card: &str| {
        let new = NewFrame {
            card: Some(card.into()),
            ..new("Login", "x")
        };
        frames::create(app, &w.root, "casa", "home", new)
    };
    assert_eq!(code(with("CAS-9")), "invalid");
    assert_eq!(open_frames(&w, "home"), [""; 0]);
    let on = with("cas-1").unwrap().id;
    links::link(app, &w.ana, "casa", "CAS-1", &on).unwrap();
    let linked = cards::get(app, &w.rui, "casa", "CAS-1").unwrap();
    assert_eq!((linked.frames.len(), &linked.frames[0].id), (1, &on));
    assert_eq!(
        (&*linked.frames[0].canvas, linked.version),
        ("home", card.version)
    );
    let view = frames::get(app, &w.rui, "casa", &on, false).unwrap();
    assert_eq!(view.cards[0].key, "CAS-1");

    archive_canvas(&w, "home", true).unwrap();
    assert!(cards::get(app, &w.rui, "casa", "CAS-1").unwrap().frames[0].archived);
    let unlinked = links::unlink(app, &w.ana, "casa", "CAS-1", &on).unwrap();
    assert!(unlinked.frames.is_empty());
    assert_eq!(
        refusal(links::link(app, &w.ana, "casa", "CAS-1", &on)),
        "canvas_archived"
    );
    assert_eq!(
        code(links::unlink(app, &w.ana, "casa", "CAS-1", &on)),
        "not_found"
    );
    // The card's events, never the frame's.
    let told_of_card = told(&w, &card.id);
    assert_eq!(
        verbs(&told_of_card),
        ["created", "frame_linked", "frame_unlinked"]
    );
    assert_eq!(told_of_card[1].payload["frame"]["title"], "Login");
    assert_eq!(verbs(&told(&w, &on)), ["created"]);
}

#[test]
fn a_frame_is_found_by_what_it_shows_and_never_by_its_code() {
    let w = World::new();
    canvas(&w, "Home");
    let body = "<style>.tangerine{}</style><script>let papaya = 1</script>\n    <h1>Bem-vindo &agrave; loja</h1><!-- guava -->";
    let on = frames::create(&w.app, &w.root, "casa", "home", new("Checkout", body)).unwrap();
    let find = |query: &str| {
        let page = PageRequest::default();
        search::search(&w.app, &w.rui, "casa", query, None, &page)
            .unwrap()
            .items
    };
    for query in ["checkout", "bem vindo", "à loja"] {
        let hits = find(query);
        assert_eq!((hits.len(), &hits[0].id), (1, &on.id), "{query}");
        assert_eq!(
            (&*hits[0].kind, hits[0].canvas.as_deref()),
            ("frame", Some("home"))
        );
        assert_eq!(hits[0].snippet.text(), "Bem-vindo à loja");
    }
    for query in ["tangerine", "papaya", "guava", "script", "h1"] {
        assert!(find(query).is_empty(), "{query}");
    }
    // As it is now.
    publish(&w.app, &on.id, 1, "<p>Nothing left</p>").unwrap();
    assert!(find("loja").is_empty());
    let renamed = FramePatch {
        title: Some("Payment".into()),
        ..FramePatch::default()
    };
    frames::update(&w.app, &w.ana, "casa", &on.id, renamed).unwrap();
    assert!(find("checkout").is_empty());
    assert_eq!(find("payment nothing").len(), 1);
    // A comment finds its frame, once.
    let comment = say(&w, &w.ana, &on.id, said("nothing at all"))
        .unwrap()
        .comment;
    let hits = find("nothing");
    assert_eq!((hits.len(), &*hits[0].title), (1, "Payment"));
    assert_eq!(find("at all")[0].comment.as_ref(), Some(&comment.id));
    frames::update(&w.app, &w.ana, "casa", &on.id, archived(true)).unwrap();
    assert!(find("nothing").is_empty());
}

#[tokio::test]
async fn the_api_has_all_of_it_and_answers_in_json_alone() {
    let w = World::new();
    let token = w.agent("casa", "bot", Role::Member).token;
    let ask = async |method: &str, path: &str, body: Option<Value>, status: u16| -> Value {
        let path = format!("/workspaces/casa{path}");
        let (found, answer) = w.api(&token, method, &path, body).await;
        assert_eq!(found, status, "{method} {path}: {answer}");
        answer
    };
    let made = ask("POST", "/canvases", Some(json!({ "name": "Home" })), 201).await;
    assert_eq!(
        (&made["slug"], &made["frames"]),
        (&json!("home"), &json!(0))
    );
    let page = "<!doctype html><script>alert(1)</script><p>Hi</p>";
    let new = json!({ "title": "Login", "body": page, "width": 390, "height": 844 });
    let on = ask("POST", "/canvases/home/frames", Some(new), 201).await;
    assert_eq!(
        (&on["x"], &on["width"], &on["kind"]),
        (&json!(0), &json!(390), &json!("html"))
    );
    assert_eq!(on["body"], Value::Null);
    let id = on["id"].as_str().unwrap();
    let at = format!("/frames/{id}");

    let shown = ask("GET", &at, None, 200).await;
    assert!(shown.get("body").is_none() && shown["cards"].is_array());
    assert_eq!(
        ask("GET", &format!("{at}?view=full"), None, 200).await["body"],
        page
    );
    let next = json!({ "base_version": 1, "replace": { "old": "Hi", "new": "Hello" } });
    let next = ask("POST", &format!("{at}/versions"), Some(next), 200).await;
    assert_eq!(next["version"], 2);
    let stale = json!({ "base_version": 1, "body": "x" });
    let stale = ask("POST", &format!("{at}/versions"), Some(stale), 409).await;
    assert_eq!(stale["error"]["current_version"], 2);
    assert_eq!(
        ask("GET", &format!("{at}/versions/1"), None, 200).await["body"],
        page
    );
    ask("GET", &format!("{at}/versions/x"), None, 404).await;
    let versions = ask("GET", &format!("{at}/versions?limit=1"), None, 200).await;
    assert_eq!(versions["items"][0]["version"], 2);
    assert!(versions["next_cursor"].is_string());
    let back = Some(json!({ "base_version": 2 }));
    let back = ask("POST", &format!("{at}/versions/1/restore"), back, 200).await;
    assert_eq!(back["version"], 3);

    let point = json!({ "body": "Here", "x": 0.5, "y": 0.125 });
    let comment = ask("POST", &format!("{at}/comments"), Some(point), 201).await;
    assert_eq!((&comment["x"], &comment["y"]), (&json!(0.5), &json!(0.125)));
    assert_eq!(comment["author"]["name"], "bot");
    let comment = format!("{at}/comments/{}", comment["id"].as_str().unwrap());
    let done = ask("PATCH", &comment, Some(json!({ "resolved": true })), 200).await;
    assert_eq!(done["resolved_by"]["name"], "bot");
    let open = ask("GET", &format!("{at}/comments?state=open"), None, 200).await;
    assert_eq!(open["items"], json!([]));
    ask("GET", &format!("{at}/comments?state=closed"), None, 400).await;

    ask("PATCH", &at, Some(json!({ "x": 10, "y": 20 })), 200).await;
    ask("PATCH", &at, Some(json!({ "archived": true })), 200).await;
    let frames = "/canvases/home/frames";
    assert_eq!(ask("GET", frames, None, 200).await["items"], json!([]));
    let away = ask("GET", &format!("{frames}?archived=true"), None, 200).await;
    assert_eq!(away["items"][0]["id"], id);
    let refused = ask("PATCH", &at, Some(json!({ "x": 0 })), 409).await;
    assert_eq!(refused["error"]["reason"], "frame_archived");
    let empty = Some(json!({ "title": "x", "kind": "svg", "body": "x" }));
    let refused = ask("POST", frames, empty, 422).await;
    let error = &refused["error"];
    assert_eq!(
        (&error["field"], &error["reason"]),
        (&json!("body"), &json!("not_svg"))
    );

    // A browser that opens an address of it has text before it, and no page.
    let request = axum::http::Request::get(format!("/api/v1/workspaces/casa{at}?view=full"))
        .header("authorization", format!("Bearer {token}"))
        .body(axum::body::Body::empty());
    let answer = w.send(request.unwrap()).await;
    let header = |name: &str| answer.headers()[name].to_str().unwrap().to_owned();
    assert_eq!(header("content-type"), "application/json");
    assert_eq!(header("x-content-type-options"), "nosniff");
}
