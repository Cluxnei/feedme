//! No workspace can read or change another's: every route, every tool and every command, with each
//! parameter of each, against a second workspace full of the same things. docs/architecture.md,
//! "Isolation", says how; a new route, tool, command or parameter is covered by being there, or fails
//! this until `meaning` says what it means.
//!
//! What is asked about the other side has to be answered exactly like the same question about
//! something that does not exist (`Side::twin`), with nothing of the other side in the answer, and to
//! leave every row of the other side as it was.

// What it checks is the same on every system.
#![cfg(unix)]

#[path = "../common/mod.rs"]
mod common;
mod inventory;
mod meaning;
mod oracle;
mod sides;

use std::sync::LazyLock;
use std::time::Duration;

use axum::body::Body;
use feedme::Error;
use feedme::service::attachments::{self, Owner, Upload};
use feedme::service::board::cards::{self, CardPatch};
use feedme::service::board::{boards, claims, comments};
use feedme::service::projects;
use feedme::service::wiki::{self, Edit};
use feedme::service::{Actor, Role, agents, auth, members, tokens};
use http_body_util::BodyExt;
use inventory::{Operation, Surface};
use meaning::{Meaning, Values, mention};
use oracle::{Bench, Report, each};
use serde_json::json;
use sides::{Caller, Copy, Credential, SECRET, Side, Template};

static TEMPLATE: LazyLock<Template> = LazyLock::new(|| {
    let make = || {
        let mut template = Template::new();
        let copy = template.copy();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        template.own.cursors = runtime.block_on(oracle::cursors(&copy, &template.own));
        template.other.cursors = runtime.block_on(oracle::cursors(&copy, &template.other));
        template
    };
    // Whoever is first may be in a runtime already.
    std::thread::spawn(make).join().unwrap()
});

/// Routes that are the same for everybody, and are asked anyway.
fn routes() -> Vec<Operation> {
    inventory::routes(&TEMPLATE.copy().router)
        .into_iter()
        // Its tools are asked one by one, and the addresses by `upload_addresses`.
        .filter(|op| op.name != "POST /mcp" && !op.name.contains(" /upload/"))
        .collect()
}

fn callers(side: &'static Side, agents: bool) -> Vec<&'static Caller> {
    let by_role = if agents { &side.agents } else { &side.people };
    ["admin", "member", "viewer"]
        .map(|role| &by_role[role])
        .into()
}

#[test]
fn api() {
    let report = Report::default();
    let routes: Vec<_> = routes().into_iter().filter(Operation::is_api).collect();
    each(&routes, async |op| {
        let mut bench = Bench::new(&TEMPLATE, op, &report);
        for side in [&TEMPLATE.own, &TEMPLATE.other] {
            bench.works_for(side, &side.agents["admin"]).await;
        }
        for caller in callers(&TEMPLATE.own, true) {
            bench.sees_nothing_as(caller).await;
        }
        bench.refuses_like_a_stranger().await;
    });
    report.finish();
}

#[test]
fn web() {
    let report = Report::default();
    let routes = routes().into_iter();
    let routes: Vec<_> = routes.filter(|op| !op.is_api() && !is_admin(op)).collect();
    each(&routes, async |op| {
        let mut bench = Bench::new(&TEMPLATE, op, &report);
        for side in [&TEMPLATE.own, &TEMPLATE.other] {
            bench.works_for(side, &side.people["admin"]).await;
        }
        let people = [&TEMPLATE.moved, &TEMPLATE.both];
        for caller in callers(&TEMPLATE.own, false).into_iter().chain(people) {
            bench.sees_nothing_as(caller).await;
        }
        bench.refuses_like_a_stranger().await;
    });
    report.finish();
}

fn is_admin(op: &Operation) -> bool {
    matches!(&op.surface, Surface::Http { path, .. } if path.starts_with("/admin"))
}

/// What whoever runs the server sees goes across workspaces, and is not there for anybody else.
#[test]
fn superadmin() {
    let report = Report::default();
    let routes: Vec<_> = routes().into_iter().filter(is_admin).collect();
    assert!(!routes.is_empty(), "/admin is somewhere else");
    each(&routes, async |op| {
        let mut bench = Bench::new(&TEMPLATE, op, &report);
        bench.works_for_superadmin().await;
        let mut others = callers(&TEMPLATE.own, false);
        others.extend([&TEMPLATE.moved, &TEMPLATE.both]);
        // Who is suspended is told that and nothing else, here as everywhere.
        others.extend(&TEMPLATE.dead);
        others.extend(&TEMPLATE.outside);
        let superadmin = &TEMPLATE.superadmin.name;
        others.retain(|caller| {
            caller.name != *superadmin && matches!(caller.credential, Credential::Session(_))
        });
        for caller in others {
            bench.is_hidden_from(caller).await;
        }
    });
    report.finish();
}

/// Suspending a workspace tells nobody outside it that it is there.
#[test]
fn a_suspended_workspace_is_not_there_either() {
    let report = Report::default();
    let (own, other) = (&TEMPLATE.own, &TEMPLATE.other);
    let routes = routes().into_iter();
    let routes: Vec<_> = routes
        .filter(|op| op.takes("ws") && !is_admin(op))
        .collect();
    each(&routes, async |op| {
        let copy = TEMPLATE.copy();
        let superadmin = actor(&copy.app, &TEMPLATE.superadmin);
        sides::suspend(
            &copy.app,
            &superadmin,
            sides::SubjectKind::Workspace,
            other.word,
        );
        let by_role = if op.is_api() {
            &own.agents
        } else {
            &own.people
        };
        let caller = &by_role["admin"];
        let mut request = Meaning { op, side: own }.request(None);
        request.insert("ws".into(), json!(other.word));
        let a = oracle::call(&copy, caller, op, &request).await;
        request.insert("ws".into(), json!(other.twin(other.word)));
        let b = oracle::call(&copy, caller, op, &request).await;
        report.compare(&TEMPLATE, caller, op, &request, (&a, &b));
        if a.ok {
            let what = format!("{} answers for a suspended workspace: {}", op.name, a.body);
            panic!("{what}");
        }
    });
    report.finish();
}

/// The addresses that `attach_file` gives, which are kept in memory: each brings files to one card of
/// one side, whatever the request says.
#[test]
fn upload_addresses() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let uploads: Vec<_> = inventory::routes(&TEMPLATE.copy().router)
            .into_iter()
            .filter(|op| op.name.contains(" /upload/"))
            .collect();
        assert!(!uploads.is_empty(), "the addresses are somewhere else");
        let give = async |copy: &Copy, side: &Side| {
            let arguments = json!({ "card": side.id("card") });
            let request = json!({ "name": "attach_file", "arguments": arguments });
            let caller = &side.agents["admin"];
            let answer = oracle::rpc(copy, caller, "tools/call", request).await;
            let (_, after) = answer.body.split_once("/upload/").expect(&answer.body);
            after.split('/').next().unwrap().to_owned()
        };
        for op in &uploads {
            for (side, opposite) in [
                (&TEMPLATE.own, &TEMPLATE.other),
                (&TEMPLATE.other, &TEMPLATE.own),
            ] {
                let mut copy = TEMPLATE.copy();
                let (secret, theirs) = (give(&copy, side).await, give(&copy, opposite).await);
                assert_ne!(secret, theirs);
                // Whoever sends: the address says whose it is, and the name nothing.
                for (n, caller) in [
                    &side.agents["viewer"],
                    &opposite.agents["admin"],
                    &TEMPLATE.dead[1],
                ]
                .into_iter()
                .enumerate()
                {
                    let folder = opposite.id("workspace_id");
                    let request: Values = [
                        ("secret".into(), json!(secret)),
                        ("name".into(), json!(format!("../{folder}/{n}.txt"))),
                        ("content".into(), json!(format!("new {n}"))),
                    ]
                    .into();
                    let answer = oracle::call(&copy, caller, op, &request).await;
                    assert!(answer.ok, "{}: {}", op.name, answer.body);
                    let sent = [("name".into(), json!(folder))].into();
                    let leaks = oracle::leaks(opposite, caller, &sent, &answer.body);
                    assert_eq!(leaks, None, "{}", op.name);
                    let (went, came) = copy.changes().expect("a file");
                    for (file, row) in went.0.iter().chain(&came.0) {
                        let leaks = oracle::leaks(opposite, caller, &Values::new(), row);
                        assert_eq!(leaks, None, "{}: {file} {row}", op.name);
                    }
                }
                // It goes with the token behind it.
                let name = &side.agents["admin"].name;
                let app = &copy.app;
                let list = tokens::list(app, &side.admin, side.word, name, &Default::default());
                let token = &list.unwrap().items[0].id;
                tokens::revoke(app, &side.admin, side.word, name, token).unwrap();
                copy.changes();
                for secret in [secret.as_str(), "nothing"] {
                    let request: Values = [
                        ("secret".into(), json!(secret)),
                        ("name".into(), json!("a.txt")),
                        ("content".into(), json!("new")),
                    ]
                    .into();
                    let caller = &side.agents["admin"];
                    let answer = oracle::call(&copy, caller, op, &request).await;
                    assert!(!answer.ok, "{}: {}", op.name, answer.body);
                    assert!(copy.changes().is_none(), "{}: refused, and writes", op.name);
                }
            }
        }
    });
}

async fn tools_of(copy: &Copy) -> Vec<Operation> {
    let caller = &TEMPLATE.own.agents["viewer"];
    let list = oracle::rpc(copy, caller, "tools/list", json!({})).await;
    inventory::tools(&serde_json::from_str(&list.body).unwrap())
}

#[test]
fn tools() {
    let report = Report::default();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let tools = runtime.block_on(tools_of(&TEMPLATE.copy()));
    each(&tools, async |op| {
        let mut bench = Bench::new(&TEMPLATE, op, &report);
        for side in [&TEMPLATE.own, &TEMPLATE.other] {
            bench.works_for(side, &side.agents["admin"]).await;
        }
        for caller in callers(&TEMPLATE.own, true) {
            bench.sees_nothing_as(caller).await;
        }
        bench.refuses_like_a_stranger().await;
    });
    report.finish();
}

/// As one caller only: under them is the API, which is asked as everybody above.
#[test]
fn commands() {
    let report = Report::default();
    each(&inventory::commands(), async |op| {
        let mut bench = Bench::new(&TEMPLATE, op, &report);
        let caller = &TEMPLATE.own.agents["admin"];
        bench.works_for(&TEMPLATE.own, caller).await;
        bench.sees_nothing_as(caller).await;
    });
    report.finish();
}

/// The texts of this side may name the other's things, by slug, key and id. Whatever then reads them
/// shows what it would for names of nothing.
#[test]
fn texts_that_name_the_other_side() {
    let report = Report::default();
    let own = &TEMPLATE.own;
    let bot = own.agents["admin"].clone();
    let write = |text: &str| {
        let copy = TEMPLATE.copy();
        let app = &copy.app;
        let actor = actor(app, &bot);
        let patch = CardPatch {
            title: Some(text.into()),
            description: Some(text.into()),
            ..CardPatch::default()
        };
        cards::update(app, &actor, own.word, own.id("card"), patch).unwrap();
        comments::create(app, &actor, own.word, own.id("card"), text.into()).unwrap();
        let edit = Edit {
            base_version: 2,
            title: Some(text.into()),
            body: Some(text.into()),
            ..Edit::default()
        };
        wiki::edit(app, &actor, own.word, own.id("page"), edit).unwrap();
        copy
    };
    let text = mention(&TEMPLATE.other);
    let theirs = write(&text);
    let nothing = write(&TEMPLATE.other.twin(&text));
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut reads: Vec<_> = routes().into_iter().filter(Operation::reads).collect();
        reads.extend(tools_of(&theirs).await.into_iter().filter(|op| {
            let reading = ["overview", "search", "activity"].contains(&op.name.as_str());
            reading
                || op.name.starts_with("get_")
                || op.name.starts_with("list_")
                || op.name.starts_with("read_")
        }));
        for op in &reads {
            let meaning = Meaning { op, side: own };
            let mut request = meaning.request(None);
            let caller = match op.surface {
                Surface::Http { .. } if !op.is_api() => &own.people["admin"],
                _ => &bot,
            };
            // What the texts say, to find them by.
            for name in ["q", "query"] {
                if op.takes(name) {
                    request.insert(name.into(), json!("page"));
                }
            }
            let a = oracle::call(&theirs, caller, op, &request).await;
            let b = oracle::call(&nothing, caller, op, &request).await;
            let sent = [("text".to_owned(), json!(text))].into();
            report.compare(&TEMPLATE, caller, op, &sent, (&a, &b));
        }
    });
    report.finish();
}

fn actor(app: &feedme::App, caller: &Caller) -> Actor {
    let credential = match &caller.credential {
        Credential::Token(token) => auth::Credential::Token(token.clone()),
        Credential::Session(secret) => auth::Credential::Session(secret.clone()),
    };
    auth::authenticate(app, &credential).unwrap()
}

/// Something of each kind happens on a side.
fn happen(app: &feedme::App, side: &Side, title: &str) {
    let bot = actor(app, &side.agents["admin"]);
    let ws = side.word;
    comments::create(app, &bot, ws, side.id("card"), format!("{ws}{SECRET}")).unwrap();
    claims::release(app, &bot, ws, side.id("held")).unwrap();
    let edit = Edit {
        base_version: side.id("version").parse().unwrap(),
        title: Some(format!("{title} {ws}{SECRET}")),
        ..Edit::default()
    };
    wiki::edit(app, &bot, ws, side.id("page"), edit).unwrap();
    agents::create(app, &side.admin, ws, &format!("{ws}-{title}"), Role::Member).unwrap();
}

/// Reads a stream until a text comes, or it ends.
async fn until(body: &mut Body, text: &str) -> String {
    let mut read = String::new();
    while !read.contains(text) {
        let frame = tokio::time::timeout(Duration::from_secs(5), body.frame());
        match frame
            .await
            .unwrap_or_else(|_| panic!("no {text} in {read}"))
        {
            Some(frame) => read += &String::from_utf8_lossy(&frame.unwrap().into_data().unwrap()),
            None => break,
        }
    }
    read
}

/// What is asked of a stream is checked with the other routes. This is about what comes later.
#[test]
fn streams_as_things_happen() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let own = &TEMPLATE.own;
        let mut streams = 0;
        for op in routes().iter().filter(|op| op.reads()) {
            let by_role = if op.is_api() {
                &own.agents
            } else {
                &own.people
            };
            let request = Meaning { op, side: own }.request(None);
            let open = async |copy: &Copy| {
                let caller = &by_role["member"];
                oracle::send(copy, caller, op, &request).await
            };
            let copy = TEMPLATE.copy();
            if !oracle::is_stream(&open(&copy).await) {
                continue;
            }
            streams += 1;
            let mut body = open(&copy).await.into_body();
            until(&mut body, ": ping").await;
            happen(&copy.app, &TEMPLATE.other, "theirs");
            happen(&copy.app, own, "ours");
            let read = until(&mut body, "heron-ours").await;
            assert!(read.contains("heron-ours"), "{}: ended", op.name);
            let sent = Values::new();
            let leaks = oracle::leaks(&TEMPLATE.other, &by_role["member"], &sent, &read);
            assert_eq!(leaks, None, "{}: {read}", op.name);

            // It ends with the right to it, and says nothing of what comes next.
            let name = &by_role["member"].name;
            let cut = |copy: &Copy| {
                let (app, ws) = (&copy.app, own.word);
                if op.is_api() {
                    let list = tokens::list(app, &own.admin, ws, name, &Default::default());
                    let token = &list.unwrap().items[0].id;
                    tokens::revoke(app, &own.admin, ws, name, token).unwrap();
                } else {
                    members::remove(app, &own.admin, ws, name).unwrap();
                }
            };
            let copy = TEMPLATE.copy();
            let mut body = open(&copy).await.into_body();
            until(&mut body, ": ping").await;
            cut(&copy);
            happen(&copy.app, own, "ours");
            let read = until(&mut body, "\"id\"").await;
            assert_eq!(read, "", "{}: goes on for somebody who is gone", op.name);
        }
        assert!(streams >= 2, "the streams of the API and of the pages");
    });
}

/// The rules that no request above comes to: a workspace keeps an admin and an open board, and those of
/// the other side do not count.
#[test]
fn the_last_one_is_counted_on_each_side() {
    let copy = TEMPLATE.copy();
    let (app, own) = (&copy.app, &TEMPLATE.own);
    let (admin, ws) = (&own.admin, own.word);
    // Nobody works on the board that is to be the last.
    claims::release(app, admin, ws, own.id("held")).unwrap();
    boards::set_archived(app, admin, ws, own.id("board"), true).unwrap();
    let left = boards::set_archived(app, admin, ws, own.id("first_board"), true);
    let refused = matches!(left, Err(Error::Project(projects::Refusal::OnlyBoard(_))));
    assert!(refused, "{left:?}");

    for other_admin in ["founder", "asleep"] {
        members::remove(app, admin, ws, other_admin).unwrap();
    }
    let left = members::remove(app, admin, ws, &own.people["admin"].name);
    assert!(matches!(left, Err(Error::Conflict(_))), "{left:?}");
}

/// What is on the other side takes no room for files on this one.
#[test]
fn files_have_room_on_each_side() {
    let bytes = |side: &Side| -> u64 {
        let copy = TEMPLATE.copy();
        let list = attachments::list(&copy.app, &side.admin, side.word, None, &Default::default());
        let sizes = list
            .unwrap()
            .items
            .into_iter()
            .map(|found| found.file.size as u64);
        sizes.sum()
    };
    let (own, other) = (&TEMPLATE.own, &TEMPLATE.other);
    assert!(bytes(other) > 100);
    let copy = TEMPLATE.copy_with_room(bytes(own) + 100);
    let upload = Upload::new("a.txt", vec![b'a'; 100]).unwrap();
    let owner = Owner::Card(own.id("card").into());
    let attach = || attachments::attach(&copy.app, &own.admin, own.word, &owner, &upload);
    attach().expect("room for it");
    let upload = Upload::new("b.txt", vec![b'b'; 1]).unwrap();
    let left = attachments::attach(&copy.app, &own.admin, own.word, &owner, &upload);
    assert!(matches!(left, Err(Error::Full(_))), "{left:?}");
}

/// A workspace with nothing in it shows the same alone and beside a full one.
#[test]
fn nothing_is_nothing_beside_the_other_side() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let ((alone, ana), (beside, too)) = (sides::empty(false), sides::empty(true));
        let request: Values = [("ws".into(), json!("heron")), ("q".into(), json!("shared"))].into();
        let pages = routes().into_iter().filter(|op| {
            let known =
                |param: &inventory::Param| !param.required || request.contains_key(&param.name);
            op.reads() && !op.is_api() && op.takes("ws") && op.params.iter().all(known)
        });
        let mut seen = 0;
        for op in pages.filter(|op| !is_admin(op)) {
            let a = oracle::call(&alone, &ana, &op, &request).await;
            let b = oracle::call(&beside, &too, &op, &request).await;
            assert!(a.ok, "{}: {}", op.name, a.body);
            assert!(oracle::same(&a, &b), "{}:\n{}\n{}", op.name, a.body, b.body);
            seen += 1;
        }
        assert!(seen > 5, "the board, the wiki, the activity and more");
    });
}

/// The commands that go on until something happens, which `commands` leaves out.
#[test]
fn commands_that_wait() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (own, other) = (&TEMPLATE.own, &TEMPLATE.other);
        let caller = &own.agents["admin"];
        let copy = TEMPLATE.copy();
        let url = oracle::serve(&copy).await;

        // From the other side's last event but one, then on.
        let since = other.id("event").parse::<i64>().unwrap() - 1;
        let args = [
            "activity",
            "--follow",
            "--json",
            "--since",
            &since.to_string(),
        ];
        let mut child = oracle::command(url, caller, &args)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let mut lines = tokio::io::AsyncBufReadExt::lines(tokio::io::BufReader::new(out));
        happen(&copy.app, other, "theirs");
        happen(&copy.app, own, "ours");
        let mut read = String::new();
        while !read.contains("heron-ours") {
            let line = tokio::time::timeout(Duration::from_secs(10), lines.next_line());
            read += &line.await.expect("a line").unwrap().expect("not the end");
        }
        assert_eq!(
            oracle::leaks(other, caller, &Values::new(), &read),
            None,
            "{read}"
        );

        // The other side has a card with this label to hand out, and this one does not.
        let label = other.id("label");
        let before = sides::Rows::read(copy.dir.path());
        for (what, then) in [("claim", &[][..]), ("work", &["--", "true"])] {
            let args = ["card", what, "--json", "--next", "--label", label];
            let wait = ["--wait", "--timeout", "1s"];
            let args = [&args[..], &wait, then].concat();
            let ran = oracle::command(url, caller, &args).output().await.unwrap();
            assert_eq!(ran.status.code(), Some(5), "nothing is ready for {what}");
        }
        assert!(before == sides::Rows::read(copy.dir.path()));
    });
}
