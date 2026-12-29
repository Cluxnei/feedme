//! `platform.db` and a file for each workspace: what is decided in one holds in the other, also when something goes
//! wrong in between, and what is wrong with one workspace is only its own.

mod common;

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use common::World;
use feedme::service::attachments::{checking, cleaning};
use feedme::service::audit::Via;
use feedme::service::auth::{self, Credential};
use feedme::service::board::cards::{self, NewCard};
use feedme::service::board::claims::{self, ClaimRequest};
use feedme::service::board::mentions;
use feedme::service::suspensions::{self, Kind, NewSuspension};
use feedme::service::{
    Actor, Role, agents, database, events, members, overview, reports, search, tasks, tokens,
    upkeep, usage, users, workspaces,
};
use feedme::{App, Config, Error, Language, backup};

fn card(title: &str) -> NewCard {
    NewCard {
        title: title.into(),
        ..NewCard::default()
    }
}

/// An agent of casa that ana answers for, with a card, and the key of that.
fn at_work(w: &World) -> (common::TestAgent, String) {
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    let agent = agents::create(&w.app, &w.ana, "casa", "bot", Role::Member).unwrap();
    let token = tokens::create(&w.app, &w.ana, "casa", "bot", "test").unwrap();
    let bot = common::TestAgent {
        actor: Actor::agent(&agent.id),
        id: agent.id,
        token: token.secret,
        token_id: token.token.id,
    };
    auth::authenticate(&w.app, &Credential::Token(bot.token.clone())).unwrap();
    let key = cards::create(&w.app, &w.ana, "casa", card("work"))
        .unwrap()
        .key;
    let request = ClaimRequest {
        card: Some(key.clone()),
        ..ClaimRequest::default()
    };
    claims::claim(&w.app, &bot.actor, "casa", request).unwrap();
    (bot, key)
}

fn verbs(w: &World, slug: &str) -> Vec<String> {
    let log = events::since(&w.app, &w.root, slug, 0, 1000).unwrap();
    let verb = |event: events::Event| format!("{} {}", event.subject.kind, event.verb);
    log.into_iter().map(verb).collect()
}

fn path_of(w: &World, slug: &str) -> std::path::PathBuf {
    let id = workspaces::get(&w.app, &w.root, slug).unwrap().workspace.id;
    w.dir.path().join(format!("workspaces/{id}.db"))
}

/// Another process writes to the file, and does not end.
#[test]
fn a_revocation_holds_at_once_when_the_workspace_s_file_is_stuck() {
    let w = World::new();
    let (bot, key) = at_work(&w);
    let raw = w.raw_of("casa");
    raw.execute_batch("BEGIN IMMEDIATE").unwrap();

    let start = Instant::now();
    let removed = members::remove(&w.app, &w.root, "casa", "ana").unwrap();
    assert!(start.elapsed() < Duration::from_secs(15));
    // It says so of the card, too: it is not released yet.
    assert_eq!(removed.agents[0].name, "bot");
    assert!(removed.agents[0].released.is_empty());
    let login = auth::authenticate(&w.app, &Credential::Token(bot.token.clone()));
    assert!(matches!(login, Err(Error::Unauthenticated)));
    let gone = workspaces::get(&w.app, &w.ana, "casa");
    assert!(matches!(gone, Err(Error::NotFound(_))));
    // The others are not held up.
    cards::create(&w.app, &w.root, "loja", card("elsewhere")).unwrap();
    assert_eq!(tasks::late(&w.app).unwrap()[0].workspace, "casa");

    raw.execute_batch("ROLLBACK").unwrap();
    assert_eq!(tasks::run_due(&w.app).unwrap(), 1);
    assert!(tasks::late(&w.app).unwrap().is_empty());
    let card = cards::get(&w.app, &w.root, "casa", &key).unwrap();
    assert!(card.claim.is_none() && card.expired_claim.is_none());
    let log = verbs(&w, "casa");
    assert!(
        log.ends_with(&["card released".into(), "member removed".into()]),
        "{log:?}"
    );
}

/// What was begun before a decision is over when it is answered, whichever process began it and wherever it was decided.
#[test]
fn a_decision_waits_for_who_writes_in_another_process() {
    let w = World::new();
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    let config = w.app.config().clone();
    let decide = |app: &App, which: usize| {
        let new = NewSuspension {
            reason: "spam".into(),
            ..NewSuspension::default()
        };
        match which {
            0 => {
                users::reset_password(app, &Actor::System, "ana", "another long password").unwrap()
            }
            1 => drop(members::remove(app, &w.root, "casa", "rui").unwrap()),
            _ => {
                drop(suspensions::suspend(app, &w.root, Via::Cli, Kind::User, "ana", new).unwrap())
            }
        }
    };
    for which in 0..3 {
        // As in a command, which has no workspace open, and then as in a server.
        for open in [false, true] {
            if which > 0 && open {
                continue;
            }
            let app = App::open(config.clone()).unwrap();
            if open {
                cards::create(&app, &w.root, "casa", card("here")).unwrap();
            }
            let over = AtomicBool::new(false);
            let (began, wait) = mpsc::channel();
            std::thread::scope(|scope| {
                let (over, w) = (&over, &w);
                scope.spawn(move || {
                    let other = w.raw_of("casa");
                    other.execute_batch("BEGIN IMMEDIATE").unwrap();
                    began.send(()).unwrap();
                    std::thread::sleep(Duration::from_millis(500));
                    over.store(true, Ordering::SeqCst);
                    other.execute_batch("COMMIT").unwrap();
                });
                wait.recv().unwrap();
                decide(&app, which);
                assert!(
                    over.load(Ordering::SeqCst),
                    "{which}, {open}: it did not wait"
                );
            });
        }
    }
    // Not for ever.
    let stuck = w.raw_of("loja");
    stuck.execute_batch("BEGIN IMMEDIATE").unwrap();
    let start = Instant::now();
    users::reset_password(&w.app, &w.root, "rui", "another long password").unwrap();
    users::reset_password(&w.app, &w.root, "root", "another long password").unwrap();
    assert!(start.elapsed() < Duration::from_secs(20));
}

/// Damaged for good, until somebody puts a backup in its place.
#[tokio::test]
async fn a_damaged_file_is_its_workspace_s_trouble_alone() {
    let w = World::new();
    let (bot, _) = at_work(&w);
    let other = w.agent("loja", "calm", Role::Member);
    let copy = w.dir.path().join("backup");
    backup::make(&w.app, &copy).unwrap();
    let path = path_of(&w, "casa");
    let World {
        dir,
        root,
        ana,
        rui,
        outsider,
        app,
    } = w;
    let config = app.config().clone();
    drop(app);
    std::fs::write(&path, vec![b'x'; 8192]).unwrap();
    let w = World {
        app: App::open(config).unwrap(),
        dir,
        root,
        ana,
        rui,
        outsider,
    };

    let (status, body) = w
        .api(&bot.token, "GET", "/workspaces/casa/cards", None)
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["code"], "workspace_unavailable");
    assert_eq!(w.api(&bot.token, "GET", "/me", None).await.0, 200);
    let (status, _) = w
        .api(&other.token, "GET", "/workspaces/loja/cards", None)
        .await;
    assert_eq!(status, 200);

    // The server starts all the same, and says who needs help.
    upkeep::start(&w.app).unwrap();
    assert_eq!(upkeep::health(&w.app), upkeep::Health::Good);
    usage::measure(&w.app).unwrap();
    claims::log_expired(&w.app).unwrap();
    let status = upkeep::status(&w.app).unwrap();
    assert_eq!(status.closed.len(), 1);
    assert_eq!(status.closed[0].0, "casa");
    // What is asked for all of them is done for the others, and says which was left out.
    let away = feedme::store::StorageConfig::Directory(w.dir.path().join("copied"));
    let copied = cleaning::copy(&w.app, w.app.store(), &*away.open().unwrap(), |_| {});
    for (left, said) in [
        (
            cleaning::delete_due(&w.app, true).map(drop),
            "0 files were deleted, and not all of",
        ),
        (
            copied.map(drop),
            "the files of the others are copied, and not",
        ),
    ] {
        let Err(Error::WorkspaceUnavailable(why)) = left else {
            panic!("{left:?}");
        };
        assert!(why.to_string().contains(said), "{why:?}");
    }
    let made = backup::make(&w.app, &w.dir.path().join("another")).unwrap();
    assert_eq!((made.files.len(), made.failed.len()), (2, 1));

    // Whoever runs the server can stop it, and its people lose what they are to lose.
    let suspend = |kind, name: &str| {
        let new = NewSuspension {
            reason: "spam".into(),
            ..NewSuspension::default()
        };
        suspensions::suspend(&w.app, &w.root, Via::Web, kind, name, new).unwrap()
    };
    suspend(Kind::Workspace, "casa");
    let refused = workspaces::get(&w.app, &w.rui, "casa");
    assert!(matches!(refused, Err(Error::Suspended(_))));
    suspend(Kind::Agent, "casa/bot");
    tokens::revoke(&w.app, &Actor::System, "casa", "bot", &bot.token_id).unwrap();
    assert_eq!(w.api(&bot.token, "GET", "/me", None).await.0, 401);
    suspensions::reinstate(
        &w.app,
        &w.root,
        Via::Web,
        Kind::Workspace,
        "casa",
        "fixed",
        None,
    )
    .unwrap();

    // With a file from a backup it goes on, and hears of what was decided meanwhile.
    std::fs::copy(
        copy.join("workspaces").join(path.file_name().unwrap()),
        &path,
    )
    .unwrap();
    std::thread::sleep(Duration::from_secs(11));
    tasks::run_due(&w.app).unwrap();
    let log = verbs(&w, "casa");
    assert!(
        log.ends_with(&["card released".into(), "token revoked".into()]),
        "{log:?}"
    );
    assert!(upkeep::status(&w.app).unwrap().closed.is_empty());
}

/// Suspending a workspace is the platform's alone: its file is not even looked at.
#[test]
fn a_workspace_is_suspended_without_its_file() {
    let w = World::new();
    let path = path_of(&w, "casa");
    let app = App::open(w.app.config().clone()).unwrap();
    // Windows moves nothing that is open.
    w.app.workspaces().close_all();
    std::fs::rename(&path, path.with_extension("away")).unwrap();
    let new = NewSuspension {
        reason: "spam".into(),
        ..NewSuspension::default()
    };
    suspensions::suspend(&app, &w.root, Via::Web, Kind::Workspace, "casa", new).unwrap();
    assert_eq!(app.workspaces().open_now(), 0);
    let refused = cards::create(&app, &w.ana, "casa", card("x"));
    assert!(matches!(refused, Err(Error::Suspended(_))));
    assert!(!path.exists());
}

/// The server is killed after a decision and before its task, or after the task and before the platform heard of it.
#[test]
fn a_decision_cut_short_is_finished_once() {
    let w = World::new();
    let kept = "CREATE TABLE kept AS SELECT * FROM tasks LIMIT 0;
        CREATE TRIGGER keep AFTER INSERT ON tasks BEGIN INSERT INTO kept SELECT * FROM tasks WHERE id = new.id; END;";
    w.raw().execute_batch(kept).unwrap();
    let before = verbs(&w, "casa").len();
    agents::create(&w.app, &w.root, "casa", "bot", Role::Member).unwrap();
    assert_eq!(verbs(&w, "casa").len(), before + 1);
    // As if the platform had not heard that it was done.
    w.raw().execute_batch("DROP TRIGGER keep").unwrap();
    let again = "INSERT INTO tasks SELECT * FROM kept";
    w.raw().execute(again, []).unwrap();
    assert_eq!(tasks::run_due(&w.app).unwrap(), 1);
    assert_eq!(verbs(&w, "casa").len(), before + 1);
    assert_eq!(w.count("SELECT count(*) FROM tasks"), 0);
    // As if it had not been done: the file is from before.
    w.raw_of("casa")
        .execute("DELETE FROM applied_tasks", [])
        .unwrap();
    w.raw().execute(again, []).unwrap();
    tasks::run_due(&w.app).unwrap();
    assert_eq!(verbs(&w, "casa").len(), before + 2);
    let found = search::search(&w.app, &w.root, "casa", "bot", None, &Default::default()).unwrap();
    assert_eq!(found.items.len(), 1);
}

#[test]
fn a_workspace_that_was_being_created_is_finished_at_the_next_start() {
    let w = World::new();
    let path = path_of(&w, "casa");
    // Its row is written, and nothing else is.
    w.raw()
        .execute(
            "UPDATE workspaces SET state = 'creating' WHERE slug = 'casa'",
            [],
        )
        .unwrap();
    let app = App::open(w.app.config().clone()).unwrap();
    w.app.workspaces().close_all();
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(
        workspaces::get(&app, &w.ana, "casa"),
        Err(Error::NotFound(_))
    ));
    let taken = workspaces::create(&app, &w.root, "casa", "Casa", Language::English);
    assert!(matches!(taken, Err(Error::Conflict(_))));
    upkeep::start(&app).unwrap();
    assert_eq!(
        cards::create(&app, &w.ana, "casa", card("x")).unwrap().key,
        "CAS-1"
    );
}

#[test]
fn a_workspace_whose_file_cannot_be_made_is_not_there() {
    let w = World::new();
    let folder = w.dir.path().join("workspaces");
    let away = w.dir.path().join("away");
    w.app.workspaces().close_all();
    std::fs::rename(&folder, &away).unwrap();
    std::fs::write(&folder, "no folder").unwrap();
    let failed = workspaces::create(&w.app, &w.root, "nova", "Nova", Language::English);
    assert!(matches!(failed, Err(Error::Internal(_))), "{failed:?}");
    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(&away, &folder).unwrap();
    assert_eq!(w.count("SELECT count(*) FROM workspaces"), 2);
    workspaces::create(&w.app, &w.root, "nova", "Nova", Language::English).unwrap();
}

/// Whoever writes to a workspace asks the platform while they hold its file. Everybody who writes to the platform and
/// then to a workspace has to have let go of the first, or two of these would wait for each other for ever.
#[test]
fn nobody_waits_for_each_other() {
    let w = World::new();
    let app = &w.app;
    w.agent("casa", "bot", Role::Member);
    let (stop, done) = (AtomicBool::new(false), AtomicUsize::new(0));
    let (ended, wait) = mpsc::channel();
    std::thread::scope(|scope| {
        let w = &w;
        type Work<'a> = Box<dyn Fn(usize) + Send + 'a>;
        let mut works: Vec<(&str, Work)> = Vec::new();
        for slug in ["casa", "loja"] {
            works.push((
                "cards",
                Box::new(move |n| {
                    let new = NewCard {
                        assignee: Some("root".into()),
                        ..card(&format!("card {n}"))
                    };
                    cards::create(app, &w.root, slug, new).unwrap();
                }),
            ));
            works.push((
                "agents",
                Box::new(move |n| {
                    let name = format!("agent-{n}");
                    agents::create(app, &w.root, slug, &name, Role::Member).unwrap();
                    agents::deactivate(app, &w.root, slug, &name).unwrap();
                }),
            ));
        }
        works.push((
            "roles",
            Box::new(move |n| {
                let role = if n % 2 == 0 {
                    Role::Viewer
                } else {
                    Role::Member
                };
                members::set(app, &w.root, "casa", "ana", role).unwrap();
            }),
        ));
        works.push((
            "suspensions",
            Box::new(move |_| {
                let new = NewSuspension {
                    reason: "spam".into(),
                    ..NewSuspension::default()
                };
                suspensions::suspend(app, &w.root, Via::Web, Kind::Agent, "casa/bot", new).unwrap();
                suspensions::reinstate(app, &w.root, Via::Web, Kind::Agent, "casa/bot", "no", None)
                    .unwrap();
            }),
        ));
        works.push((
            "reports",
            Box::new(move |_| {
                let new = reports::NewReport {
                    what: reports::What::Workspace,
                    id: None,
                    reason: "x".into(),
                };
                reports::create(app, &w.root, "casa", new).unwrap();
            }),
        ));
        works.push((
            "the server's own",
            Box::new(move |_| {
                tasks::run_due(app).unwrap();
                claims::log_expired(app).unwrap();
                usage::measure(app).unwrap();
                app.workspaces().close_idle();
            }),
        ));
        // Another process, which shares no lock of ours but SQLite's.
        works.push((
            "feedme admin",
            Box::new(move |n| {
                let role = if n % 2 == 0 { "viewer" } else { "member" };
                let start = Instant::now();
                let ran = std::process::Command::new(env!("CARGO_BIN_EXE_feedme"))
                    .args([
                        "admin",
                        "set-member",
                        "--workspace",
                        "loja",
                        "--username",
                        "rui",
                        "--role",
                        role,
                    ])
                    .env("FEEDME_DB", w.dir.path().join("test.db"))
                    .output()
                    .unwrap();
                // SQLite lets another process queue for five seconds, and on a slow disk that may be too short here. It
                // is then told so, and does not wait for ever, which is what this is about.
                let gave_up = String::from_utf8_lossy(&ran.stderr).contains("database is locked")
                    && start.elapsed() >= Duration::from_secs(5);
                assert!(
                    ran.status.success() || gave_up,
                    "after {:?}: {ran:?}",
                    start.elapsed()
                );
            }),
        ));
        let mut waiting = BTreeMap::new();
        for (at, (name, work)) in works.into_iter().enumerate() {
            let (stop, done, ended) = (&stop, &done, ended.clone());
            waiting.insert(at, name);
            scope.spawn(move || {
                let mut n = 0;
                let worked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // Twice at least, however long one round takes on this machine: one that waits for ever is
                    // caught below.
                    while n < 2 || !stop.load(Ordering::Relaxed) {
                        work(n);
                        n += 1;
                    }
                }));
                done.fetch_add(n, Ordering::Relaxed);
                // One that failed has ended too: that is another fault than to wait for ever.
                let worked = worked.map_err(|why| match why.downcast::<String>() {
                    Ok(why) => *why,
                    Err(_) => "it panicked".into(),
                });
                ended.send((at, worked)).unwrap();
            });
        }
        std::thread::sleep(Duration::from_secs(4));
        stop.store(true, Ordering::Relaxed);
        let mut failed = Vec::new();
        while !waiting.is_empty() {
            let Ok((at, worked)) = wait.recv_timeout(Duration::from_secs(60)) else {
                // A thread that never ends would keep the test from failing. Past what the harness keeps for itself.
                let waiting: Vec<_> = waiting.values().collect();
                let _ = writeln!(std::io::stderr(), "these wait for ever: {waiting:?}");
                std::process::exit(101);
            };
            let name = waiting.remove(&at);
            failed.extend(worked.err().map(|why| (name, why)));
        }
        assert!(failed.is_empty(), "{failed:#?}");
    });
    assert!(tasks::late(app).unwrap().is_empty());
    assert!(done.load(Ordering::Relaxed) > 20);
}

/// However many workspaces there are.
#[test]
fn few_files_are_open_with_many_workspaces() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config::new(dir.path().join("test.db"));
    config.workspaces.open = 4;
    let app = App::open(config).unwrap();
    for n in 0..30 {
        workspaces::create(
            &app,
            &Actor::System,
            &format!("ws-{n}"),
            "W",
            Language::English,
        )
        .unwrap();
        assert!(app.workspaces().open_now() <= 4);
    }
    // All at once, and with the server's own rounds among them.
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let app = &app;
            scope.spawn(move || {
                for n in 0..30 {
                    let slug = format!("ws-{}", (n * 7 + thread) % 30);
                    cards::create(app, &Actor::System, &slug, card("x")).unwrap();
                    assert!(app.workspaces().open_now() <= 4);
                }
            });
        }
        upkeep::start(&app).unwrap();
        claims::log_expired(&app).unwrap();
    });
    assert_eq!(upkeep::health(&app), upkeep::Health::Good);
}

/// The way into a workspace's file without somebody's `Access` is for the server's own work. Whoever is listed here
/// takes the id of the workspace from the platform or from what the server found itself, never from a request.
#[test]
fn only_the_server_s_own_work_opens_a_file_for_nobody() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(&root.join("src"), &mut files);
    let uses = |words: &[&str]| -> Vec<String> {
        let mut found: Vec<String> = files
            .iter()
            .filter(|file| {
                let text = std::fs::read_to_string(file).unwrap();
                let text = text
                    .split("#[cfg(test)]\nmod tests")
                    .next()
                    .unwrap()
                    .to_owned();
                words.iter().any(|word| text.contains(word))
            })
            .map(|file| {
                file.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        found.sort();
        found
    };
    assert_eq!(
        uses(&["upkeep_read(", "upkeep_write(", "settle_in("]),
        [
            "src/backup.rs",
            "src/service/attachments/checking.rs",
            "src/service/attachments/cleaning.rs",
            "src/service/attachments/records.rs",
            "src/service/board/claims.rs",
            "src/service/board/mentions.rs",
            "src/service/database.rs",
            "src/service/overview/work.rs",
            "src/service/tasks.rs",
            "src/service/upkeep.rs",
            "src/service/usage.rs",
        ]
    );
    // And the platform is asked by the service layer, which checks.
    let asks = uses(&["platform_read(", "platform_write(", "platform_write_told("]);
    let outside: Vec<_> = asks
        .iter()
        .filter(|file| !file.starts_with("src/service/"))
        .collect();
    assert_eq!(outside, ["src/app.rs", "src/backup.rs", "src/http.rs"]);
}

/// What another process does reaches who follows a workspace, though nothing in this one tells of it.
#[tokio::test]
async fn a_change_by_feedme_admin_is_seen_without_opening_the_file_for_nothing() {
    let w = World::new();
    let id = workspaces::get(&w.app, &w.root, "casa")
        .unwrap()
        .workspace
        .id;
    let app = App::open(w.app.config().clone()).unwrap();
    let before = app.workspaces().stamp(&id);
    assert_eq!(app.workspaces().stamp(&id), before);
    members::set(&w.app, &w.root, "casa", "rui", Role::Member).unwrap();
    assert_ne!(app.workspaces().stamp(&id), before);
    assert_eq!(app.workspaces().open_now(), 0);
}

// ---- Nobody but SQLite opens a database ----

/// What a server does that counts what its databases do, far more often than once a minute, and then what the test asks for.
#[test]
#[ignore = "the server of the test below, which starts it"]
fn a_server_that_looks_at_its_databases_all_the_time() {
    let Some(database) = std::env::var_os("FEEDME_TEST_DATABASE") else {
        return;
    };
    let app = App::open(Config::new(database)).unwrap();
    let watching = app.clone();
    std::thread::spawn(move || {
        loop {
            feedme::service::database::keep(&watching).unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    for line in std::io::stdin().lines() {
        match line.unwrap().split_once(' ').unwrap() {
            ("card", title) => {
                cards::create(&app, &Actor::System, "casa", card(title)).unwrap();
            }
            ("stop", agent) => {
                agents::deactivate(&app, &Actor::System, "casa", agent).unwrap();
            }
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
        println!("\nit is done");
    }
}

/// On Unix, a process that opens a database besides SQLite, and closes it, has no lock on it any more. Whoever comes from
/// outside then takes itself for the last one, and deletes the log that the server goes on writing to.
#[test]
fn what_was_answered_is_there_whoever_looked_at_the_files_meanwhile() {
    let w = World::new();
    let bot = w.agent("casa", "bot", Role::Member);
    let database = w.app.config().database.clone();
    let World { app, dir, .. } = w;
    drop(app);
    let mut server = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "a_server_that_looks_at_its_databases_all_the_time",
            "--exact",
        ])
        .args(["--ignored", "--nocapture"])
        .env("FEEDME_TEST_DATABASE", &database)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut asks = server.stdin.take().unwrap();
    let mut answers = std::io::BufReader::new(server.stdout.take().unwrap()).lines();
    let mut ask = |what: &str| {
        writeln!(asks, "{what}").unwrap();
        assert!(answers.any(|line| line.unwrap() == "it is done"), "{what}");
    };
    let from_outside = |arguments: &[&str]| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_feedme"));
        let command = command.arg("admin").args(arguments);
        command.env("FEEDME_DB", &database).output().unwrap()
    };
    for round in 0..3 {
        ask(&format!("card before {round}"));
        ask("wait a little");
        // It opens every database, and closes it.
        let status = from_outside(&["status"]);
        assert!(status.status.success(), "{status:?}");
        ask(&format!("card after {round}"));
    }
    ask("stop bot");
    from_outside(&["status"]);
    // And whoever needs the databases for themselves sees that they are not.
    let undo = from_outside(&["split", "undo"]);
    let why = String::from_utf8_lossy(&undo.stderr).into_owned();
    assert!(why.contains("open in another process"), "{why}");
    server.kill().unwrap();
    server.wait().unwrap();

    let app = App::open(Config::new(&database)).unwrap();
    let all = cards::list(
        &app,
        &Actor::System,
        "casa",
        &Default::default(),
        &Default::default(),
    );
    let mut titles: Vec<String> = all
        .unwrap()
        .items
        .into_iter()
        .map(|card| card.title)
        .collect();
    titles.sort();
    let expected = [
        "after 0", "after 1", "after 2", "before 0", "before 1", "before 2",
    ];
    assert_eq!(titles, expected);
    assert!(
        feedme::service::auth::authenticate(
            &app,
            &feedme::service::auth::Credential::Token(bot.token)
        )
        .is_err()
    );
    drop(dir);
}

/// A database that is open here is opened by SQLite alone, or the process loses its locks (`src/db/plain.rs`, which refuses
/// what it can see). So nothing else opens files at all, but for what is no database.
#[test]
fn files_are_opened_where_it_is_known_which() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(&root.join("src"), &mut files);
    let opens = [
        "File::open(",
        "File::create(",
        "File::options(",
        "OpenOptions",
        "fs::read(",
        "fs::write(",
        "fs::copy(",
        "fs::hard_link(",
        "fs::read_to_string(",
        "private_file(",
    ];
    let mut found: Vec<String> = files
        .iter()
        .filter(|file| {
            let text = std::fs::read_to_string(file).unwrap();
            let text = text.split("#[cfg(test)]\nmod tests").next().unwrap();
            opens.iter().any(|open| text.contains(open))
        })
        .map(|file| {
            let file = file.strip_prefix(root).unwrap().to_string_lossy();
            file.replace('\\', "/")
        })
        .collect();
    // The commands for agents, which are on other machines and have no database.
    found.retain(|file| !file.starts_with("src/cli/remote/"));
    found.sort();
    assert_eq!(
        found,
        [
            // A secret that a file has.
            "src/cli/storage.rs",
            "src/db/plain.rs",
            // How it is done on each system.
            "src/os/unix.rs",
            "src/os/windows.rs",
            // Not a file: the bytes of one.
            "src/service/attachments/compound.rs",
            // The attached files.
            "src/store/directory.rs",
        ]
    );
}

/// In `boards`, `pages`, `canvases` and `board_settings`, `project_id` is a project, and everywhere else it is the workspace, whose id
/// the first project has: a query that mistakes one for the other works until there is a second project. So a statement that is
/// given `workspace_id()` asks nothing of those four by it.
#[test]
fn no_board_or_page_is_looked_for_by_the_workspace() {
    let mistakes = |text: &str| -> Vec<String> {
        let mut found = Vec::new();
        for (at, _) in text.match_indices("workspace_id()") {
            // The statement that it is given to.
            let before = &text[..at];
            let calls = ["query_all(", "query_row(", ".execute(", "prepare("];
            let Some(start) = calls.iter().filter_map(|call| before.rfind(call)).max() else {
                continue;
            };
            // One before it, which has ended.
            let depth = before[start..]
                .chars()
                .fold((0, false), |(depth, ended), c| {
                    let depth = depth + i32::from(c == '(') - i32::from(c == ')');
                    (depth, ended || c == ')' && depth == 0)
                });
            if depth.1 {
                continue;
            }
            let words: Vec<&str> = before[start..]
                .split(|c: char| !(c.is_alphanumeric() || "_.".contains(c)))
                .filter(|word| !word.is_empty())
                .collect();
            for (n, word) in words.iter().enumerate() {
                if !["boards", "pages", "canvases", "board_settings"].contains(word) {
                    continue;
                }
                // `boards bo`, or `boards` alone.
                let alias = words
                    .get(n + 1)
                    .filter(|next| next.chars().all(|c| c.is_ascii_lowercase()) && next.len() <= 6);
                let column = match alias {
                    Some(alias) => format!("{alias}.project_id"),
                    None => "project_id".to_owned(),
                };
                if words.contains(&column.as_str()) {
                    found.push(words[..n + 1].join(" "));
                }
            }
        }
        found
    };
    // As it was written once.
    let wrong = r#"query_all(db, "SELECT col.id FROM boards b JOIN board_columns col ON col.board_id = b.id
        WHERE b.project_id = ?1", [access.workspace_id()], id)"#;
    assert_eq!(mistakes(wrong).len(), 1);
    assert_eq!(
        mistakes(&wrong.replace("b.project_id", "col.project_id")).len(),
        0
    );
    let alone = r#"tx.execute("UPDATE pages SET slug = ?2 WHERE project_id = ?1", (access.workspace_id(), slug))"#;
    assert_eq!(mistakes(alone).len(), 1);
    assert_eq!(mistakes(&alone.replace("pages", "canvases")).len(), 1);

    let mut files = Vec::new();
    sources(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    for file in files {
        let found = mistakes(&std::fs::read_to_string(&file).unwrap());
        assert!(found.is_empty(), "{}: {found:?}", file.display());
    }
}

/// A few damaged files are no reason to go back to another version, and one that this version cannot bring up to date is.
#[test]
fn the_version_is_at_fault_for_what_it_does_and_not_for_damaged_files() {
    let w = World::new();
    for n in 0..11 {
        let slug = format!("ws-{n}");
        workspaces::create(&w.app, &w.root, &slug, "W", Language::English).unwrap();
    }
    let start = |damage: &[&str]| {
        w.app.workspaces().close_all();
        for slug in damage {
            std::fs::write(path_of(&w, slug), vec![b'x'; 8192]).unwrap();
        }
        let app = App::open(w.app.config().clone()).unwrap();
        upkeep::start(&app).unwrap();
        upkeep::health(&app)
    };
    assert_eq!(start(&[]), upkeep::Health::Good);
    assert_eq!(start(&["ws-1", "ws-2"]), upkeep::Health::Good);
    assert_eq!(
        start(&["ws-3", "ws-4", "ws-5", "ws-6", "ws-7"]),
        upkeep::Health::Bad,
        "seven of thirteen"
    );

    let w = World::new();
    w.raw_of("casa")
        .pragma_update(None, "user_version", 1000)
        .unwrap();
    let app = App::open(w.app.config().clone()).unwrap();
    upkeep::start(&app).unwrap();
    assert_eq!(upkeep::health(&app), upkeep::Health::Bad);
}

/// A platform.db may come from anywhere, in a backup. What it says is not a way out of the folder.
#[test]
fn names_in_a_database_lead_nowhere_else() {
    let w = World::new();
    let outside = w.dir.path().join("outside.db");
    std::fs::write(&outside, "somebody else's").unwrap();
    let casa: String = w
        .raw()
        .query_row("SELECT id FROM workspaces WHERE slug = 'casa'", [], |row| {
            row.get(0)
        })
        .unwrap();
    for id in [
        "../outside",
        "",
        "..",
        "/outside",
        "outside",
        &casa.to_uppercase(),
    ] {
        assert!(w.app.workspaces().path(id).is_err(), "{id}");
    }
    assert!(w.app.workspaces().path(&casa).is_ok());

    let home = feedme::db::Home::new(&w.app.config().database);
    let own = home.platform();
    for name in [
        "../outside.db",
        "outside.db",
        "a/b.v1.db",
        ".v1.db",
        "x.v1-.db",
        "x.v1-2a.db",
    ] {
        let origin = serde_json::json!({
            "kept_as": name, "at": 0, "settled": true, "last_account_event": 0, "migrations": []
        });
        let sql = "INSERT INTO settings VALUES ('origin', ?1) ON CONFLICT DO UPDATE SET value = excluded.value";
        w.raw().execute(sql, [origin.to_string()]).unwrap();
        let refused = format!("{:?}", feedme::split::forget(&home).unwrap_err());
        assert!(refused.contains("none of feedme's"), "{refused}");
        assert!(own.exists() && outside.exists());
    }
}

fn sources(folder: &std::path::Path, into: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        match path.is_dir() {
            true => sources(&path, into),
            false => into.push(path),
        }
    }
}

/// With a thousand workspaces, one round of the server's own took longer than Docker waits before it kills.
#[test]
fn a_server_that_stops_opens_no_more_files_for_its_own_rounds() {
    type Round = fn(&App) -> feedme::Result<()>;
    let rounds: [(&str, Round); 11] = [
        ("start", upkeep::start),
        ("claims", |app| claims::log_expired(app).map(drop)),
        ("sizes", usage::measure),
        ("report", database::keep),
        ("tables", database::size_tables),
        ("overview", |app| overview::tally(app, || true)),
        ("old counts", overview::tidy),
        ("mentions", mentions::catch_up),
        ("removed files", |app| {
            cleaning::delete_due(app, false).map(drop)
        }),
        ("checks", |app| {
            checking::check_next(app, &mut Default::default()).map(drop)
        }),
        ("antivirus", checking::tidy),
    ];
    let w = World::new();
    for (name, round) in rounds {
        let opened = |stops: bool| {
            let app = App::open(w.app.config().clone()).unwrap();
            if stops {
                app.shut_down();
            }
            round(&app).unwrap();
            app.workspaces().open_now()
        };
        // First, since it does nothing: some have less to do the second time.
        assert_eq!(opened(true), 0, "{name}");
        assert_eq!(opened(false), 2, "{name}: it is no test of this");
    }
}
