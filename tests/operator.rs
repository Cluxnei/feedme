//! `feedme admin`, the real binary on the database of a feedme that runs: what is left to whoever runs an instance when
//! somebody is locked out, or abuses it. Each test looks at what it does to the people and agents, not at its words.

mod common;

use std::io::Write;
use std::process::{Command, Stdio};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::service::attachments::{self, Owner, Upload};
use feedme::service::board::cards::{self, NewCard};
use feedme::service::{Actor, Role, auth, suspensions};
use feedme::{App, Error};
use serde_json::{Value, json};

struct Ran {
    done: bool,
    out: String,
    err: String,
}

impl Ran {
    #[track_caller]
    fn ok(self) -> String {
        assert!(self.done, "{}", self.err);
        self.out
    }

    #[track_caller]
    fn refused(self, why: &str) {
        assert!(
            !self.done && self.err.contains(why),
            "{:?} {:?}",
            self.out,
            self.err
        );
    }
}

/// `input` is what is piped to it, as a password is.
fn admin(w: &World, arguments: &[&str], input: &str) -> Ran {
    let mut child = Command::new(env!("CARGO_BIN_EXE_feedme"))
        .arg("admin")
        .args(arguments)
        .env("FEEDME_DB", w.dir.path().join("test.db"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // It may refuse before it reads.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let output = child.wait_with_output().unwrap();
    Ran {
        done: output.status.success(),
        out: String::from_utf8(output.stdout).unwrap(),
        err: String::from_utf8(output.stderr).unwrap(),
    }
}

fn run(w: &World, arguments: &[&str]) -> Ran {
    admin(w, arguments, "")
}

fn session(app: &App, username: &str, password: &str) -> Result<String, Error> {
    auth::log_in(app, username, password, "test")
}

/// Opens a page as a browser with this session does.
async fn open(w: &World, session: &str, path: &str) -> StatusCode {
    let request = Request::builder().uri(path);
    let request = request.header(header::COOKIE, format!("feedme_session={session}"));
    w.send(request.body(Body::empty()).unwrap()).await.status()
}

async fn board(w: &World, token: &str) -> StatusCode {
    w.api(token, "GET", "/workspaces/casa/boards", None).await.0
}

#[tokio::test]
async fn an_instance_is_set_up_from_nothing() {
    let w = World::new();
    // An instance is a folder.
    let folder = w.dir.path().join("new");
    std::fs::create_dir(&folder).unwrap();
    let database = folder.join("feedme.db");
    let database = database.to_str().unwrap();
    let init = [
        "--db",
        database,
        "init",
        "--username",
        "eva",
        "--workspace",
        "lar",
    ];
    admin(&w, &init, "short\n").refused("password");
    admin(&w, &init, "a long enough one\n").ok();
    // Only the first user is made without anybody's leave.
    let again = [
        "--db",
        database,
        "init",
        "--username",
        "mallory",
        "--workspace",
        "other",
    ];
    admin(&w, &again, "a long enough one\n").refused("");

    let rui = [
        "--db",
        database,
        "create-user",
        "--username",
        "rui",
        "--workspace",
        "lar",
        "--role",
        "viewer",
    ];
    admin(&w, &rui, "another long one\n").ok();
    run(
        &w,
        &[
            "--db",
            database,
            "create-workspace",
            "--slug",
            "loja",
            "--as",
            "rui",
        ],
    )
    .refused("");
    run(
        &w,
        &[
            "--db",
            database,
            "create-workspace",
            "--slug",
            "loja",
            "--as",
            "eva",
        ],
    )
    .ok();
    let bot = [
        "--db",
        database,
        "create-agent",
        "--workspace",
        "lar",
        "--name",
        "bot",
        "--as",
        "eva",
    ];
    let made = run(&w, &bot);
    // Alone on stdout, for a script to keep.
    let token = made.ok();
    assert!(
        token.starts_with("fdm_") && token.lines().count() == 1,
        "not only a token"
    );

    let app = App::open(feedme::Config::new(database)).unwrap();
    session(&app, "eva", "a long enough one").unwrap();
    session(&app, "rui", "another long one").unwrap();
    assert!(session(&app, "mallory", "a long enough one").is_err());
    let agent = auth::Credential::Token(token.trim().into());
    auth::authenticate(&app, &agent).unwrap();
}

#[tokio::test]
async fn a_new_password_lets_its_owner_in_and_everybody_else_out() {
    let w = World::new();
    let agent = w.agent("casa", "codex", Role::Member).token;
    let stolen = session(&w.app, "ana", PASSWORD).unwrap();
    assert_eq!(open(&w, &stolen, "/w/casa/board").await, StatusCode::OK);

    let reset = ["reset-password", "--username", "ana"];
    admin(&w, &reset, "short\n").refused("password");
    admin(
        &w,
        &["reset-password", "--username", "nobody"],
        "a new password\n",
    )
    .refused("not found");
    // Refused, it changed nothing.
    assert_eq!(open(&w, &stolen, "/w/casa/board").await, StatusCode::OK);

    let said = admin(&w, &reset, "a new password\n").ok();
    assert!(!said.contains("a new password"));
    assert_eq!(
        open(&w, &stolen, "/w/casa/board").await,
        StatusCode::SEE_OTHER
    );
    assert!(session(&w.app, "ana", PASSWORD).is_err());
    let own = session(&w.app, "ana", "a new password").unwrap();
    assert_eq!(open(&w, &own, "/w/casa/board").await, StatusCode::OK);
    // Nobody else is any the worse.
    session(&w.app, "rui", PASSWORD).unwrap();
    assert_eq!(board(&w, &agent).await, StatusCode::OK);
}

#[tokio::test]
async fn a_member_comes_in_and_is_taken_out() {
    let w = World::new();
    let member = |role| {
        [
            "set-member",
            "--workspace",
            "casa",
            "--username",
            "outsider",
            "--role",
            role,
        ]
    };
    let who = session(&w.app, "outsider", PASSWORD).unwrap();
    assert_eq!(open(&w, &who, "/w/casa/board").await, StatusCode::NOT_FOUND);
    run(&w, &member("boss")).refused("boss");
    run(&w, &member("member")).ok();
    assert_eq!(open(&w, &who, "/w/casa/board").await, StatusCode::OK);
    run(
        &w,
        &[
            "remove-member",
            "--workspace",
            "casa",
            "--username",
            "outsider",
        ],
    )
    .ok();
    assert_eq!(open(&w, &who, "/w/casa/board").await, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn whoever_abuses_the_instance_is_stopped_and_let_back_in() {
    let w = World::new();
    let agent = w.agent("casa", "codex", Role::Member).token;
    let who = session(&w.app, "ana", PASSWORD).unwrap();
    let suspend = |kind, name, by| {
        [
            "suspend",
            kind,
            name,
            "--reason",
            "Flood",
            "--note",
            "seen twice",
            "--as",
            by,
        ]
    };
    let reinstate = |kind, name| {
        [
            "reinstate",
            kind,
            name,
            "--reason",
            "They stopped",
            "--as",
            "root",
        ]
    };

    // Only in the name of who may, and never the last who can undo it.
    run(&w, &suspend("user", "rui", "ana")).refused("");
    run(&w, &suspend("user", "root", "root")).refused("");
    run(&w, &suspend("user", "nobody", "root")).refused("not found");
    run(
        &w,
        &[
            "suspend",
            "user",
            "ana",
            "--reason",
            "x",
            "--until",
            "2020-01-01",
            "--as",
            "root",
        ],
    )
    .refused("until");
    assert_eq!(open(&w, &who, "/w/casa/board").await, StatusCode::OK);

    // The server is another process, and goes by it from the next request on.
    run(&w, &suspend("agent", "casa/codex", "root")).ok();
    assert_eq!(board(&w, &agent).await, StatusCode::FORBIDDEN);
    assert_eq!(open(&w, &who, "/w/casa/board").await, StatusCode::OK);
    run(&w, &suspend("user", "ana", "root")).ok();
    assert_ne!(open(&w, &who, "/w/casa/board").await, StatusCode::OK);
    let listed = run(&w, &["suspensions"]).ok();
    assert!(
        listed.contains("agent casa/codex suspended") && listed.contains("user ana suspended"),
        "{listed}"
    );

    run(&w, &reinstate("agent", "casa/codex")).ok();
    run(&w, &reinstate("user", "ana")).ok();
    assert_eq!(board(&w, &agent).await, StatusCode::OK);
    session(&w.app, "ana", PASSWORD).unwrap();
    assert_eq!(run(&w, &["suspensions"]).ok(), "");

    run(&w, &suspend("workspace", "casa", "root")).ok();
    assert_eq!(board(&w, &agent).await, StatusCode::FORBIDDEN);
    run(&w, &reinstate("workspace", "casa")).ok();
    assert_eq!(board(&w, &agent).await, StatusCode::OK);

    run(&w, &["ban", "outsider", "--reason", "Spam", "--as", "root"]).ok();
    assert!(session(&w.app, "outsider", PASSWORD).is_err());
    assert!(
        run(&w, &["suspensions"])
            .ok()
            .contains("user outsider banned without an end")
    );
    // A ban does not become something that ends by itself.
    let ending = [
        "suspend",
        "user",
        "outsider",
        "--reason",
        "x",
        "--until",
        "2999-01-01",
        "--as",
        "root",
    ];
    run(&w, &ending).refused("it is banned, since 20");
    run(&w, &ending).refused(" by root");
    run(&w, &ending).refused("reinstate first");
    assert!(
        run(&w, &["suspensions"])
            .ok()
            .contains("user outsider banned without an end")
    );
    let shown = run(&w, &["show", "agent", "casa/codex"]).ok();
    assert!(shown.contains("  root (admin)"), "{shown}");

    // Who did what, and why, is kept, with that it was done here.
    let log = run(&w, &["audit-log"]).ok();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 7, "{log}");
    assert!(
        lines[0].contains("(cli) banned user outsider: Spam"),
        "{log}"
    );
    assert!(
        lines.iter().all(|line| line.contains(" root (cli) ")),
        "{log}"
    );
    assert_eq!(
        run(&w, &["audit-log", "--limit", "2"]).ok().lines().count(),
        2
    );
}

#[tokio::test]
async fn a_report_is_read_and_closed() {
    let w = World::new();
    let agent = w.agent("casa", "codex", Role::Member).token;
    let card = json!({"title": "Buy these pills"});
    let (_, card) = w
        .api(&agent, "POST", "/workspaces/casa/cards", Some(card))
        .await;
    // No text comes in with these. If one ever did, this is where it would do harm.
    let sql = "UPDATE cards SET description = 'a' || char(7) || char(27) || '[31mb'";
    w.execute(sql, []).unwrap();
    let report = json!({"type": "card", "id": card["key"], "reason": "It is an advertisement"});
    let (status, answer) = w
        .api(&agent, "POST", "/workspaces/casa/reports", Some(report))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    let list = run(&w, &["reports"]).ok();
    assert!(
        list.contains("It is an advertisement") && list.lines().count() == 1,
        "{list}"
    );
    let reference = list.split(' ').next().unwrap();
    run(&w, &["read-report", reference, "--as", "ana"]).refused("");
    let read = run(&w, &["read-report", reference, "--as", "root"]).ok();
    // What others wrote does not drive the terminal of who reads it.
    assert!(
        read.contains("pills") && !read.contains(['\u{1b}', '\u{7}']),
        "{read:?}"
    );
    run(
        &w,
        &[
            "close-report",
            reference,
            "--outcome",
            "Told them",
            "--as",
            "root",
        ],
    )
    .ok();
    assert_eq!(run(&w, &["reports"]).ok(), "");
    assert!(
        run(&w, &["reports", "--closed"])
            .ok()
            .contains("[Told them]")
    );
    let log = run(&w, &["audit-log"]).ok();
    assert_eq!(log.matches(reference).count(), 2, "{log}");

    let usage: Value = serde_json::from_str(&run(&w, &["usage", "--json"]).ok()).unwrap();
    assert!(usage.is_array());
}

#[test]
fn removed_files_are_deleted_for_good_and_no_others() {
    let w = World::new();
    if std::env::var_os("FEEDME_TEST_S3_ENDPOINT").is_some() {
        return; // They are not in this directory.
    }
    let new = NewCard {
        title: "Files".into(),
        ..NewCard::default()
    };
    let card = Owner::Card(cards::create(&w.app, &w.ana, "casa", new).unwrap().key);
    let attach = |name: &str| {
        let upload = Upload::new(name, name.as_bytes().to_vec()).unwrap();
        attachments::attach(&w.app, &w.ana, "casa", &card, &upload)
            .unwrap()
            .file
            .id
    };
    let (kept, removed) = (attach("kept.txt"), attach("removed.txt"));
    attachments::remove(&w.app, &w.ana, "casa", &removed).unwrap();
    let there = |id: &str| {
        let mut folders = std::fs::read_dir(w.dir.path().join("files")).unwrap();
        folders.any(|folder| folder.unwrap().path().join(id).exists())
    };
    assert!(
        there(&kept) && there(&removed),
        "a removed file waits, for a database that is restored"
    );
    run(&w, &["delete-removed-files"]).ok();
    assert!(there(&kept) && !there(&removed));
}

/// The web's way to do the same, for what is not a person: tests/suspension.rs has those.
#[tokio::test]
async fn an_admin_suspends_an_agent_and_a_workspace_on_the_web() {
    let w = World::new();
    let agent = w.agent("casa", "codex", Role::Member).token;
    let root = session(&w.app, "root", PASSWORD).unwrap();
    let send = async |method: &str, path: &str, form: String| {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::COOKIE, format!("feedme_session={root}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        w.send(request.body(Body::from(form)).unwrap()).await
    };
    for path in ["/admin/agents/casa/codex", "/admin/workspaces/casa"] {
        let page = text(send("GET", path, String::new()).await).await;
        let (_, csrf) = page.split_once("name=\"csrf\" value=\"").unwrap();
        let csrf = csrf.split('"').next().unwrap();
        let post = async |action, password| {
            let form = [
                ("csrf", csrf),
                ("action", action),
                ("reason", "Flood"),
                ("password", password),
            ];
            let form = serde_urlencoded::to_string(form).unwrap();
            send("POST", path, form).await.status()
        };
        assert_ne!(post("suspend", "wrong").await, StatusCode::SEE_OTHER);
        // Only people are banned.
        assert_ne!(post("ban", PASSWORD).await, StatusCode::SEE_OTHER);
        assert_eq!(board(&w, &agent).await, StatusCode::OK, "{path}");
        assert_eq!(post("suspend", PASSWORD).await, StatusCode::SEE_OTHER);
        assert_eq!(board(&w, &agent).await, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(post("reinstate", "").await, StatusCode::SEE_OTHER);
        assert_eq!(board(&w, &agent).await, StatusCode::OK, "{path}");
    }
    let none = suspensions::list(&w.app, &Actor::System, &Default::default()).unwrap();
    assert!(none.items.is_empty());
}

#[test]
fn an_admin_who_is_suspended_is_told_as_whoever_runs_the_instance() {
    let w = World::new();
    let password = "correct horse battery";
    let new = ["create-user", "--username", "eva", "--admin"];
    admin(&w, &new, password).ok();
    let suspend = |name, by| {
        let why = ["--reason", "Flood.", "--as", by];
        [&["suspend", "user", name][..], &why].concat()
    };
    run(&w, &suspend("eva", "root")).ok();
    let ran = run(&w, &suspend("rui", "eva"));
    for agents in ["Stop here", "your user", "this agent"] {
        assert!(!ran.err.contains(agents), "{}", ran.err);
    }
    assert!(ran.err.contains("The reason: Flood."), "{}", ran.err);
    ran.refused("--as is suspended");

    // Whoever was named is fine here: it is the workspace that is not.
    let why = ["--reason", "Flood.", "--as", "root"];
    run(&w, &[&["suspend", "workspace", "casa"][..], &why].concat()).ok();
    let new = ["create-agent", "--workspace", "casa", "--name", "bot"];
    let ran = run(&w, &[&new[..], &["--as", "root"]].concat());
    assert!(!ran.err.contains("--as"), "{}", ran.err);
    assert!(!ran.err.contains("Stop here"), "{}", ran.err);
    ran.refused("the workspace is suspended. The reason: Flood.");
}
