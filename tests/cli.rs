//! The commands for agents: the real binary, against a real server in another process.

mod common;
#[cfg(unix)]
#[path = "cli/unix.rs"]
mod unix;
#[cfg(windows)]
#[path = "cli/windows.rs"]
mod windows;

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use common::{World, serve_file};
use feedme::service::attachments::{self, Owner, Upload};
use feedme::service::board::{boards, cards};
use feedme::service::{Actor, Role};
use feedme::{App, Config};
use serde_json::{Value, json};
#[cfg(unix)]
use unix as os;
#[cfg(windows)]
use windows as os;

const FEEDME: &str = env!("CARGO_BIN_EXE_feedme");
const SOON: Duration = Duration::from_secs(10);

struct Server {
    w: World,
    child: Child,
    address: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn serve(w: &World, address: &str) -> (Child, String) {
    serve_file(&w.dir.path().join("test.db"), address)
}

impl Server {
    fn new() -> Self {
        let w = World::new();
        let (child, address) = serve(&w, "127.0.0.1:0");
        Self { w, child, address }
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn start(&mut self) {
        (self.child, _) = serve(&self.w, &self.address);
    }

    fn agent(&self, name: &str, role: Role) -> Cli {
        let token = self.w.agent("casa", name, role).token;
        Cli {
            url: Some(format!("http://{}", self.address)),
            token: Some(token),
            home: self.w.dir.path().join(name),
        }
    }

    fn member(&self) -> Cli {
        self.agent("codex", Role::Member)
    }

    fn sql(&self, sql: &str) {
        self.w.execute(sql, []).unwrap();
    }

    fn expire_claims(&self) {
        self.sql("UPDATE card_claims SET expires_at = 1000");
    }
}

/// The command line, as one agent has it set up.
#[derive(Clone)]
struct Cli {
    url: Option<String>,
    token: Option<String>,
    home: PathBuf,
}

struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl From<Output> for Ran {
    fn from(output: Output) -> Self {
        Self {
            code: output.status.code().expect("it was not killed"),
            out: String::from_utf8(output.stdout).unwrap(),
            err: String::from_utf8(output.stderr).unwrap(),
        }
    }
}

impl Ran {
    #[track_caller]
    fn exits(self, code: i32) -> Self {
        assert_eq!(self.code, code, "out: {}\nerr: {}", self.out, self.err);
        self
    }

    #[track_caller]
    fn says(self, text: &str) -> Self {
        assert!(self.err.contains(text), "{text:?} is not in {:?}", self.err);
        self
    }
}

impl Cli {
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(FEEDME);
        command.args(args).env_clear();
        os::at_home(&mut command, &self.home);
        command.env("PATH", std::env::var_os("PATH").unwrap());
        // Where what ran is counted, when coverage is measured.
        if let Some(file) = std::env::var_os("LLVM_PROFILE_FILE") {
            command.env("LLVM_PROFILE_FILE", file);
        }
        for (name, value) in [("FEEDME_URL", &self.url), ("FEEDME_TOKEN", &self.token)] {
            if let Some(value) = value {
                command.env(name, value);
            }
        }
        command.stdin(Stdio::null());
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        command
    }

    fn run(&self, args: &[&str]) -> Ran {
        self.command(args).output().unwrap().into()
    }

    fn pipe(&self, args: &[&str], input: &str) -> Ran {
        let mut child = self.command(args).stdin(Stdio::piped()).spawn().unwrap();
        // It may refuse before it reads.
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        child.wait_with_output().unwrap().into()
    }

    #[track_caller]
    fn ok(&self, args: &[&str]) -> String {
        self.run(args).exits(0).out
    }

    /// Runs it with `--json` and parses the answer.
    #[track_caller]
    fn json(&self, args: &[&str]) -> Value {
        let out = self.ok(&[&["--json"], args].concat_after_noun());
        serde_json::from_str(&out).unwrap_or_else(|_| panic!("not JSON: {out}"))
    }

    /// Creates a card and returns its key.
    #[track_caller]
    fn card(&self, title: &str) -> String {
        let card = self.json(&["card", "create", title]);
        card["key"].as_str().unwrap().to_owned()
    }

    fn start(&self, args: &[&str]) -> Running {
        Running::of(self.command(args).spawn().unwrap())
    }
}

/// `--json` goes after the command, where people write it.
trait AfterNoun {
    fn concat_after_noun(&self) -> Vec<&'static str>;
}

impl AfterNoun for [&[&str]; 2] {
    fn concat_after_noun(&self) -> Vec<&'static str> {
        let mut args: Vec<&str> = self[1].to_vec();
        args.insert(1, self[0][0]);
        // Leaked: a test's arguments, once each.
        args.into_iter()
            .map(|arg| &*Box::leak(arg.to_owned().into_boxed_str()))
            .collect()
    }
}

/// A command that is still going.
struct Running {
    child: Child,
    out: Receiver<String>,
    err: Receiver<String>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_lines(from: impl Read + Send + 'static) -> Receiver<String> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(from).lines() {
            if sender.send(line.unwrap()).is_err() {
                return;
            }
        }
    });
    receiver
}

/// The first line with this text, dropping the ones before.
#[track_caller]
fn wait_for(lines: &Receiver<String>, text: &str) -> String {
    let mut seen = Vec::new();
    loop {
        match lines.recv_timeout(SOON) {
            Ok(line) if line.contains(text) => return line,
            Ok(line) => seen.push(line),
            Err(_) => panic!("{text:?} never came, only {seen:?}"),
        }
    }
}

impl Running {
    fn of(mut child: Child) -> Self {
        let out = read_lines(child.stdout.take().unwrap());
        let err = read_lines(child.stderr.take().unwrap());
        Self { child, out, err }
    }

    #[track_caller]
    fn code(&mut self) -> i32 {
        let start = Instant::now();
        while start.elapsed() < SOON {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code().expect("it was not killed");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("it is still running");
    }
}

/// Polls, for what another process does in its own time.
#[track_caller]
fn eventually(what: &str, check: impl Fn() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < SOON, "never: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn login_checks_and_keeps_the_token() {
    let s = Server::new();
    let env = s.member();
    let token = env.token.clone().unwrap();
    let url = env.url.clone().unwrap();
    let cli = Cli {
        url: None,
        token: None,
        ..env.clone()
    };
    let file = os::config_file(&cli.home);

    cli.run(&["whoami"]).exits(6).says("feedme login");
    cli.pipe(&["login"], &token).exits(2).says("--url");
    cli.pipe(&["login", "--url", &url], "fdm_wrong\n").exits(6);
    assert!(!file.exists(), "a token that does not work is not kept");

    let done = cli.pipe(&["login", "--url", &url], &format!("{token}\n"));
    let done = done.exits(0);
    assert!(done.out.contains("codex in casa"), "{}", done.out);
    assert!(!done.out.contains(&token) && !done.err.contains(&token));
    os::assert_private(&file);
    os::assert_private(file.parent().unwrap());
    assert!(cli.ok(&["whoami"]).starts_with("codex (member) in casa"));

    // Again over a file that others could read.
    os::let_others_read(&file);
    cli.pipe(&["login", "--url", &url], &token).exits(0);
    os::assert_private(&file);

    // The environment wins, but the saved token stays with its server.
    let elsewhere = Cli {
        url: Some("http://127.0.0.1:1".into()),
        ..cli.clone()
    };
    elsewhere
        .run(&["whoami"])
        .exits(6)
        .says("saved token is for");
    let other = Cli {
        token: Some(s.w.agent("casa", "other", Role::Viewer).token),
        ..cli
    };
    assert!(other.ok(&["whoami"]).starts_with("other (viewer)"));
}

/// It has password hashes, and so do the files that SQLite puts beside it.
#[test]
fn the_database_is_its_owners_alone() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("data").join("feedme.db");
    let mut init = Command::new(FEEDME);
    init.args(["admin", "--db"]).arg(&database);
    init.args(["init", "--username", "ana", "--workspace", "casa"]);
    let mut init = init.stdin(Stdio::piped()).spawn().unwrap();
    let mut stdin = init.stdin.take().unwrap();
    stdin.write_all(b"a long enough password\n").unwrap();
    assert!(init.wait().unwrap().success());
    let (mut server, _) = serve_file(&database, "127.0.0.1:0");
    let data = database.parent().unwrap();
    for name in [
        "platform.db",
        "platform.db-wal",
        "platform.db-shm",
        "workspaces",
    ] {
        // It listens before it writes anything, and SQLite makes these two when it does.
        eventually(name, || data.join(name).exists());
        os::assert_private(&data.join(name));
    }
    let of_workspaces = std::fs::read_dir(data.join("workspaces")).unwrap();
    let of_workspaces: Vec<_> = of_workspaces.map(|file| file.unwrap().path()).collect();
    // Those beside it come and go as the server opens and closes it.
    let databases = of_workspaces.iter();
    let databases = databases.filter(|file| file.extension().is_some_and(|kind| kind == "db"));
    assert_eq!(databases.map(|file| os::assert_private(file)).count(), 1);
    server.kill().unwrap();
    server.wait().unwrap();
}

/// A cron job with a wrong path would make copies of nothing, and say that all is well.
#[test]
fn only_init_and_restore_make_an_instance() {
    let folder = tempfile::tempdir().unwrap();
    let data = folder.path().join("data");
    let database = data.join("feedme.db");
    let to = folder.path().join("copy");
    let run = |arguments: &[&str]| {
        let mut command = Command::new(FEEDME);
        command.args(["admin", "--db"]).arg(&database);
        let output = command.args(arguments).stdin(Stdio::null()).output();
        let output = output.unwrap();
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        (output.status.code(), said)
    };
    let create = ["create-user", "--username", "ana"];
    let commands: [&[&str]; 9] = [
        &["backup", "--to", to.to_str().unwrap()],
        &["status"],
        &["database"],
        &["overview"],
        &["delete-removed-files"],
        &["split", "undo"],
        &["split", "forget", "--yes"],
        &["split", "check"],
        &create,
    ];
    let refuses = || {
        for arguments in commands {
            let (code, said) = run(arguments);
            assert_eq!(code, Some(1), "{arguments:?}: {said}");
            for part in [data.to_str().unwrap(), "--db", "FEEDME_DB"] {
                assert!(said.contains(part), "{arguments:?}: {said}");
            }
        }
        assert!(!to.exists());
    };
    // The folder is not there, and then it is empty.
    refuses();
    assert!(!data.exists());
    std::fs::create_dir(&data).unwrap();
    refuses();
    assert_eq!(std::fs::read_dir(&data).unwrap().count(), 0);
}

/// `feedme admin database | head -1`, with whoever reads gone before the first word.
#[test]
fn nobody_reading_is_a_quiet_end() {
    let s = Server::new();
    let database = s.w.dir.path().join("test.db");
    let to = s.w.dir.path().join("copy");
    let to = to.to_str().unwrap();
    let admin: [&[&str]; 6] = [
        &["database"],
        &["database", "--json"],
        &["status"],
        &["overview"],
        &["usage"],
        &["backup", "--to", to],
    ];
    let mut commands = Vec::new();
    for arguments in admin {
        let mut command = Command::new(FEEDME);
        command.args(["admin", "--db"]).arg(&database);
        command.args(arguments);
        commands.push(command);
    }
    for arguments in [&["completions", "bash"][..], &["--help"]] {
        let mut command = Command::new(FEEDME);
        command.args(arguments);
        commands.push(command);
    }
    for mut command in commands {
        // Its reading end is closed.
        let (_, closed) = std::io::pipe().unwrap();
        let output = command.stdout(closed).stderr(Stdio::piped()).output();
        let output = output.unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && said.is_empty(),
            "{command:?}: {said}"
        );
    }
    // What fails still says so with its code.
    let (_, closed) = std::io::pipe().unwrap();
    let mut command = Command::new(FEEDME);
    command.args(["admin", "--db"]).arg(&database);
    command.args(["backup", "--to", to]);
    command.stdout(closed.try_clone().unwrap()).stderr(closed);
    assert_eq!(command.status().unwrap().code(), Some(1));
}

/// The SDK told of each call in three lines, and the warnings were lost among them.
#[test]
fn a_call_of_mcp_that_goes_well_is_not_in_the_log() {
    let w = World::new();
    let token = w.agent("casa", "bot", Role::Member).token;
    let mut server = common::server(&w.dir.path().join("test.db"), "127.0.0.1:0")
        // A slow disk has the server warn of its own rounds, which is not what this is about.
        .env("FEEDME_SLOW_QUERY_MS", "0")
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let first = lines.next().unwrap().unwrap();
    let address = first.split_once("http://").unwrap().1.trim().to_owned();
    for _ in 0..3 {
        let call = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "list_cards", "arguments": {} }
        });
        let agent: ureq::Agent = feedme::cli::http_agent().build().into();
        let answer = agent
            .post(format!("http://{address}/mcp"))
            .header("authorization", format!("Bearer {token}"))
            .header("accept", "application/json, text/event-stream")
            .content_type("application/json")
            .send(call.to_string());
        assert!(answer.unwrap().status().is_success());
    }
    server.kill().unwrap();
    server.wait().unwrap();
    let rest: Vec<String> = lines.map(|line| line.unwrap()).collect();
    assert!(rest.is_empty(), "{rest:#?}");
}

/// Its log goes to a file or a journal: colours are for a terminal.
#[test]
fn the_log_has_no_colours_in_a_file() {
    let w = World::new();
    let mut server = common::server(&w.dir.path().join("test.db"), "127.0.0.1:0")
        .env_remove("NO_COLOR")
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let line = lines.next().unwrap().unwrap();
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(
        line.contains("http://") && !line.contains('\u{1b}'),
        "{line:?}"
    );
}

/// The commands that make a workspace take each language of the web UI.
#[test]
fn a_workspace_can_be_made_in_any_language() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("feedme.db");
    let admin = |arguments: &[&str]| {
        let mut command = Command::new(FEEDME);
        command.args(["admin", "--db"]).arg(&database);
        let command = command.args(arguments).stdin(Stdio::piped());
        let mut child = command.stderr(Stdio::piped()).spawn().unwrap();
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(b"a long enough password\n");
        let output = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        (output.status.success(), said)
    };
    let init = ["init", "--username", "ana", "--workspace", "casa"];
    let (made, said) = admin(&[&init[..], &["--language", "es"]].concat());
    assert!(made, "{said}");
    let create = |slug: &str, language: &str| {
        let words = ["create-workspace", "--slug", slug, "--language", language];
        admin(&[&words[..], &["--as", "ana"]].concat())
    };
    for (slug, language) in [("tokyo", "ja"), ("taipei", "zh-Hant"), ("cairo", "ar")] {
        let (made, said) = create(slug, language);
        assert!(made, "{language}: {said}");
    }
    assert!(!create("fake", "en-XA").0);
    let app = App::open(Config::new(database)).unwrap();
    for (slug, first) in [("casa", "Por hacer"), ("tokyo", "未着手")] {
        let board = boards::get(&app, &Actor::System, slug, None).unwrap();
        assert_eq!(board.columns[0].name, first);
    }
}

#[test]
fn exit_codes_and_errors() {
    let s = Server::new();
    let cli = s.member();
    let key = cli.card("One");

    cli.run(&["card", "nonsense"]).exits(2);
    cli.run(&["card", "show", "CARD-99"]).exits(3);
    cli.run(&["card", "claim", "--next", "--label", "none"])
        .exits(5);
    cli.run(&["card", "done", &key]).exits(4).says("no claim");
    cli.run(&["card", "edit", &key, "--title", ""])
        .exits(2)
        .says("title");
    cli.run(&["agent", "create", "new"]).exits(6);
    let viewer = s.agent("viewer", Role::Viewer);
    viewer.run(&["card", "create", "No"]).exits(6);

    let with = |url: &str, token: Option<&str>| Cli {
        url: Some(url.into()),
        token: token.map(Into::into),
        home: cli.home.clone(),
    };
    let url = cli.url.clone().unwrap();
    with(&url, Some("fdm_no")).run(&["whoami"]).exits(6);
    with(&url, None)
        .run(&["whoami"])
        .exits(6)
        .says("FEEDME_TOKEN");
    let nobody = with("http://127.0.0.1:1", Some("t"));
    nobody.run(&["whoami"]).exits(7).says("cannot reach");
    let far = with("http://feedme.invalid", Some("t"));
    far.run(&["whoami"]).exits(2).says("--allow-http");
    far.run(&["whoami", "--allow-http"]).exits(7);

    // A refusal says what to do next, in this surface's own commands.
    for (args, exit, next) in [
        (
            &["card", "show", "CARD-99"][..],
            3,
            "next: `feedme card list`",
        ),
        (&["page", "show", "lost"], 3, "next: `feedme page list`"),
        (
            &["card", "claim", "--next", "--label", "x"],
            5,
            "next: add --wait",
        ),
        (
            &["card", "claim", "CARD-99", "--lease", "8h"],
            2,
            "from 1m to 4h",
        ),
    ] {
        cli.run(args).exits(exit).says(next);
    }

    // With --json, errors are JSON too, on stderr, and stdout has nothing but answers.
    let missing = cli.run(&["card", "show", "CARD-99", "--json"]).exits(3);
    let error: Value = serde_json::from_str(&missing.err).unwrap();
    assert_eq!(
        error,
        json!({ "error": { "code": "not_found", "message": "card not found" } })
    );
    assert_eq!(missing.out, "");
    let none = cli.run(&["card", "claim", "--next", "--label", "x", "--json"]);
    let none = none.exits(5);
    assert_eq!(none.out, "{\"card\":null}\n");
    assert!(none.err.contains("nothing_ready"));

    // So are those about the arguments, wherever `--json` is among them.
    for args in [
        &["card", "create", "--json"][..],
        &["--json", "card", "list"],
        &["card", "create", "x", "--priority", "huge", "--json"],
        &["card", "list", "--json", "--nonsense"],
        &["card", "list", "--json", "--claimed", "--unclaimed"],
        &["card", "--json"],
    ] {
        let refused = cli.run(args).exits(2);
        assert_eq!(refused.out, "", "{args:?}");
        let error: Value = serde_json::from_str(&refused.err).unwrap();
        assert_eq!(error["error"]["code"], "usage", "{args:?}");
        let message = error["error"]["message"].as_str().unwrap();
        assert!(!message.is_empty() && !message.starts_with("error:"));
    }
    let plain = cli.run(&["card", "work", "--", "x", "--json"]).exits(2);
    assert!(plain.err.starts_with("error: "), "{}", plain.err);
    let help = cli.ok(&["card", "list", "--json", "--help"]);
    assert!(help.contains("Usage:"));
    assert!(cli.ok(&["--version"]).starts_with("feedme "));
}

#[test]
fn a_redirect_does_not_get_the_token() {
    let s = Server::new();
    let to = s.member().url.unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0; 4096]);
        let answer = format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n");
        stream.write_all(answer.as_bytes()).unwrap();
    });
    let cli = Cli {
        url: Some(url),
        ..s.agent("other", Role::Member)
    };
    cli.run(&["whoami"]).exits(1).says("redirects to");
}

#[test]
fn a_request_says_which_command_it_is_for_and_nothing_more() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut lines = BufReader::new(&stream).lines().map(Result::unwrap);
        let head: Vec<String> = lines.by_ref().take_while(|line| !line.is_empty()).collect();
        let answer = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
        (&stream).write_all(answer).unwrap();
        head
    });
    let s = Server::new();
    let cli = Cli {
        url: Some(url),
        ..s.member()
    };
    cli.run(&["search", "a secret", "--limit", "5"]);
    let head = asked.join().unwrap();
    let name = |line: &&String| line.to_lowercase().starts_with("feedme-command:");
    let said: Vec<_> = head.iter().filter(name).collect();
    let [said] = said[..] else {
        panic!("{head:?}");
    };
    assert_eq!(said.split_once(": ").unwrap().1, "search");
}

#[test]
fn cards_from_creation_to_the_archive() {
    let s = Server::new();
    let cli = s.member();
    let long = "Steps:\n\n- one\n- \"two\" ção\n";
    let args = ["card", "create", "Limit logins", "--body-file", "-"];
    let more = ["--labels", "api,web", "--priority", "high", "--json"];
    let made = cli.pipe(&[&args[..], &more].concat(), long).exits(0);
    let made: Value = serde_json::from_str(&made.out).unwrap();
    let key = made["key"].as_str().unwrap();
    assert_eq!(made["description"], long);
    assert_eq!(made["labels"], json!(["api", "web"]));

    let shown = cli.ok(&["card", "show", key]);
    assert!(
        shown.starts_with(&format!("{key} Limit logins\n")),
        "{shown}"
    );
    assert!(shown.contains("priority: high\n") && shown.ends_with(long));
    assert!(!shown.contains('\x1b'), "no colour in a pipe");

    let second = cli.card("Second");
    cli.ok(&["card", "block", &second, "--by", key]);
    let list = cli.ok(&["card", "list"]);
    assert!(
        list.contains(&format!("{second} Second [A fazer], blocked by {key}")),
        "{list}"
    );
    let ready = cli.json(&["card", "list", "--ready"]);
    assert_eq!(ready["items"].as_array().unwrap().len(), 1);
    assert_eq!(ready["next_cursor"], Value::Null);
    cli.ok(&["card", "unblock", &second, "--by", key]);

    let first = cli.run(&["card", "list", "--limit", "1"]).exits(0);
    let cursor = first
        .err
        .split_whitespace()
        .skip_while(|word| *word != "--cursor");
    let cursor = cursor.clone().nth(1).unwrap().trim_end_matches(',');
    let rest = cli.ok(&["card", "list", "--cursor", cursor]);
    assert!(rest.starts_with(&second), "{rest}");
    let all = cli.json(&["card", "list", "--all"]);
    assert_eq!(all["items"].as_array().unwrap().len(), 2);

    let edited = cli.ok(&[
        "card",
        "edit",
        key,
        "--add-labels",
        "Urgent",
        "--remove-labels",
        "web",
    ]);
    assert!(edited.contains("#api #urgent"), "{edited}");
    let edited = cli.ok(&[
        "card",
        "edit",
        key,
        "--title",
        "Limit",
        "--assignee",
        "codex",
    ]);
    assert!(
        edited.contains("title: \"Limit logins\" -> \"Limit\""),
        "{edited}"
    );
    let edited = cli.json(&["card", "edit", key, "--unassign", "--labels", ""]);
    assert_eq!(
        (&edited["assignee"], &edited["labels"]),
        (&Value::Null, &json!([]))
    );

    cli.ok(&["card", "move", &second, "--top"]);
    assert!(cli.ok(&["card", "list"]).starts_with(&second));
    let moved = cli.json(&["card", "move", key, "Em andamento"]);
    assert_eq!(moved["column"]["name"], "Em andamento");

    let comment = cli.pipe(
        &["card", "comment", key, "--body-file", "-", "--json"],
        "Hm\n",
    );
    let comment: Value = serde_json::from_str(&comment.exits(0).out).unwrap();
    let id = comment["id"].as_str().unwrap();
    cli.ok(&["card", "comment", key, "--edit", id, "--body", "- Done"]);
    assert!(cli.ok(&["card", "comments", key]).contains("- Done"));

    cli.ok(&["card", "archive", key]);
    assert!(cli.ok(&["card", "list", "--archived"]).starts_with(key));
    cli.ok(&["card", "unarchive", key]);
    let hits = cli.json(&["search", "limit", "--kind", "card"]);
    assert_eq!(hits["items"][0]["title"], format!("{key} Limit"));
}

#[test]
fn search_shows_what_the_page_commands_take() {
    let s = Server::new();
    let cli = s.member();
    cli.ok(&[
        "page",
        "create",
        "How we deploy",
        "--slug",
        "deploys",
        "--body",
        "Carefully",
    ]);
    cli.card("Carefully");
    let hits = cli.json(&["search", "carefully"]);
    let slugs: Vec<_> = hits["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| (hit["kind"].as_str().unwrap(), hit["slug"].clone()))
        .collect();
    assert!(
        slugs.contains(&("page", json!("deploys"))) && slugs.contains(&("card", Value::Null)),
        "{slugs:?}"
    );
    let found = cli.ok(&["search", "carefully", "--kind", "page"]);
    assert!(
        found.starts_with("page: How we deploy (deploys)\n"),
        "{found}"
    );
}

#[test]
fn without_configuration_every_command_says_to_log_in() {
    let s = Server::new();
    let nobody = Cli {
        url: None,
        token: None,
        home: s.member().home,
    };
    for args in [
        &["whoami"][..],
        &["limits"],
        &["workspace", "show"],
        &["card", "list"],
        &["card", "work", "--next", "--", "true"],
        &["page", "show", "x"],
        &["search", "x"],
        &["activity"],
        &["mcp"],
    ] {
        nobody.run(args).exits(6).says("feedme login");
    }
    let refused = nobody.run(&["whoami", "--json"]).exits(6);
    let error: Value = serde_json::from_str(&refused.err).unwrap();
    assert_eq!(error["error"]["code"], "no_token");
}

#[test]
fn a_stale_edit_never_overwrites() {
    let s = Server::new();
    let (cli, other) = (s.member(), s.agent("other", Role::Member));

    let key = cli.card("One");
    let edit = |cli: &Cli, base: &[&str]| {
        let args = ["card", "edit", &key, "--body", "text"];
        cli.run(&[&args[..], base].concat())
    };
    edit(&cli, &[]).exits(2).says("--base-version");
    edit(&cli, &["--base-version", "1"]).exits(0);
    edit(&other, &["--base-version", "1"])
        .exits(4)
        .says("card show");

    cli.ok(&[
        "page",
        "create",
        "Guide",
        "--body",
        "# A\n\none\n\n# B\n\ntwo",
    ]);
    let whole = |cli: &Cli, base: &[&str]| {
        let args = ["page", "edit", "guide", "--body-file", "-"];
        cli.pipe(&[&args[..], base].concat(), "# A\n\none more\n\n# B\n\ntwo")
    };
    whole(&cli, &[]).exits(2).says("page show guide");
    whole(&cli, &["--base-version", "1"]).exits(0);
    let refused = whole(&other, &["--base-version", "1"]).exits(4);
    refused.says("page diff guide --from 1");
    let json = cli.run(&[
        "page",
        "edit",
        "guide",
        "--body",
        "x",
        "--base-version",
        "1",
        "--json",
    ]);
    let error: Value = serde_json::from_str(&json.exits(4).err).unwrap();
    assert_eq!(error["error"]["current_version"], 2);
    let section = ["page", "section", "guide", "B", "--body", "three"];
    cli.run(&section).exits(2);
    cli.ok(&[&section[..], &["--base-version", "2"]].concat());
    cli.run(&["page", "restore", "guide", "1"]).exits(2);

    // An edit that cannot lose anything needs no version, however many there are at once.
    let appends: Vec<_> = (0..6)
        .map(|n| cli.start(&["page", "append", "guide", "--body", &format!("line {n}")]))
        .collect();
    for mut append in appends {
        assert_eq!(append.code(), 0);
    }
    let body = cli.ok(&["page", "show", "guide", "--body"]);
    assert!(
        (0..6).all(|n| body.contains(&format!("line {n}"))),
        "{body}"
    );
    // Unless it is told one.
    let append = [
        "page",
        "append",
        "guide",
        "--body",
        "x",
        "--base-version",
        "1",
    ];
    cli.run(&append).exits(4);
}

#[test]
fn pages_from_files_and_back() {
    let s = Server::new();
    let cli = s.member();
    let text = "# Setup\n\nRun it.\n\n## Port\n\n3000";
    let made = cli.pipe(&["page", "create", "Guia rápido", "--body-file", "-"], text);
    assert!(made.exits(0).out.starts_with("guia-rapido: Guia rápido"));
    cli.ok(&["page", "create", "Child", "--parent", "guia-rapido"]);
    assert_eq!(
        cli.ok(&["page", "tree"]),
        "guia-rapido: Guia rápido\n  child: Child\n"
    );
    let tree = cli.json(&["page", "tree"]);
    assert_eq!(tree["items"][0]["children"][0]["slug"], "child");

    let read = cli.run(&["page", "show", "guia-rapido", "--body"]).exits(0);
    assert_eq!(
        (read.out.as_str(), read.err.as_str()),
        (text, "version 1\n")
    );
    assert!(
        cli.ok(&["page", "show", "guia-rapido", "--outline"])
            .contains("## Port (#port")
    );
    let section = cli.ok(&["page", "show", "guia-rapido", "--section", "Port", "--body"]);
    assert_eq!(section.trim(), "3000");

    // Files end in a line break that the passage does not have.
    let file = |name: &str, text: &str| {
        std::fs::create_dir_all(&cli.home).unwrap();
        let path = cli.home.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let (old, new) = (file("old", "3000\n"), file("new", "8080\n"));
    let replace = [
        "page",
        "replace",
        "guia-rapido",
        "--old-file",
        &old,
        "--new-file",
        &new,
    ];
    cli.ok(&[&replace[..], &["--summary", "New port"]].concat());
    cli.run(&replace).exits(2);
    let diff = cli.ok(&["page", "diff", "guia-rapido"]);
    assert!(diff.contains("-3000") && diff.contains("+8080"), "{diff}");
    assert!(
        cli.ok(&["page", "versions", "guia-rapido"])
            .contains(": New port")
    );
    let back = ["page", "restore", "guia-rapido", "1", "--base-version", "2"];
    assert_eq!(cli.json(&back)["version"], 3);
    let at = cli.ok(&["page", "show", "guia-rapido", "--at", "2", "--body"]);
    assert!(at.contains("8080"));

    // What should have written the text failed: that is not an empty text.
    let args = [
        "page",
        "edit",
        "child",
        "--base-version",
        "1",
        "--body-file",
        "-",
    ];
    cli.pipe(&args, "").exits(2).says("empty");
    cli.run(&["page", "append", "child"])
        .exits(2)
        .says("--body-file");
    cli.run(&["page", "append", "child", "--body-file", "/nowhere"])
        .exits(2);

    cli.ok(&["page", "create", "Other"]);
    let moved = cli.json(&["page", "move", "child", "--position", "0"]);
    assert_eq!(moved["parent"], "guia-rapido");
    let moved = cli.json(&["page", "move", "child", "--top-level", "--position", "0"]);
    assert_eq!(
        (&moved["parent"], &moved["position"]),
        (&Value::Null, &json!(0))
    );
    assert_eq!(
        cli.json(&["page", "move", "child", "--loose"])["place"],
        "loose"
    );
    cli.ok(&["page", "rename", "child", "note"]);
    cli.ok(&["page", "label", "note", "a", "b"]);
    assert!(
        cli.ok(&["page", "list", "--loose", "--label", "a"])
            .starts_with("note: Child [a, b]")
    );
    cli.ok(&["page", "append", "note", "--body", "See [[guia-rapido]]"]);
    assert_eq!(
        cli.ok(&["page", "backlinks", "guia-rapido"]),
        "note: Child\n"
    );
    cli.ok(&["page", "archive", "note"]);
    cli.run(&["page", "append", "note", "--body", "x"]).exits(4);
    cli.ok(&["page", "unarchive", "note"]);
}

#[test]
fn frames_from_files_and_back() {
    let s = Server::new();
    let (cli, viewer) = (s.member(), s.agent("viewer", Role::Viewer));
    cli.card("Card");
    cli.ok(&["canvas", "create", "Home"]);
    std::fs::create_dir_all(&cli.home).unwrap();
    let file = |name: &str, text: &str| {
        let path = cli.home.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let page = file("page.html", "<h1>One</h1>\n");
    let made = ["frame", "create", "home", "Login", &page, "--card", "CAS-1"];
    let made = cli.json(&made);
    assert_eq!(
        (&made["kind"], &made["version"]),
        (&json!("html"), &json!(1))
    );
    let id = made["id"].as_str().unwrap();
    let chart = file("chart.SVG", "<svg/>");
    let chart = cli.json(&["frame", "create", "home", "Chart", &chart]);
    assert_eq!(chart["kind"], "svg");
    assert!(
        cli.ok(&["frame", "list", "home"])
            .contains(&format!("{id}: Login, html, version 1"))
    );
    assert!(
        cli.ok(&["card", "show", "CAS-1"])
            .contains(&format!("frames: {id}"))
    );
    assert!(
        cli.ok(&["search", "one"])
            .contains(&format!("frame: Login ({id})"))
    );

    // Out as it is, and in again.
    let out = viewer.run(&["frame", "show", id, "--body"]).exits(0);
    assert_eq!(out.out, "<h1>One</h1>\n");
    out.says("version 1");
    let publish = ["frame", "publish", id, "-"];
    cli.pipe(&publish, "<h1>Two</h1>")
        .exits(2)
        .says("--base-version");
    let publish = [&publish[..], &["--base-version", "1"]].concat();
    cli.pipe(&publish, "").exits(2).says("stdin is empty");
    cli.pipe(&publish, "<h1>Two</h1>").exits(0);
    cli.pipe(&publish, "<h1>Three</h1>")
        .exits(4)
        .says("frame show");
    assert_eq!(
        cli.ok(&["frame", "show", id, "--body", "--at", "1"]),
        "<h1>One</h1>\n"
    );
    viewer.pipe(&publish, "x").exits(6);
    cli.ok(&["frame", "restore", id, "1", "--base-version", "2"]);
    assert!(
        cli.ok(&["frame", "versions", id])
            .contains("(version 1 again)")
    );

    cli.run(&["frame", "move", id]).exits(2).says("where to?");
    let moved = cli.json(&["frame", "move", id, "--x", "-20", "--y", "5"]);
    assert_eq!((&moved["x"], &moved["y"]), (&json!(-20), &json!(5)));
    let comment = [
        "frame", "comment", id, "--body", "Hm", "--x", "0.5", "--y", "0.5",
    ];
    let comment = cli.json(&comment);
    let comment = comment["id"].as_str().unwrap();
    let said = viewer.ok(&["frame", "comments", id]);
    assert!(
        said.contains("comment 1, version 3, at 0.500,0.500") && said.contains("\n  Hm"),
        "{said}"
    );
    cli.ok(&[
        "frame",
        "comment",
        id,
        "--body",
        "Done",
        "--reply-to",
        comment,
        "--resolve",
    ]);
    assert!(cli.ok(&["frame", "comments", id]).contains("no comments"));
    cli.ok(&["frame", "reopen", id, comment]);
    cli.ok(&["frame", "comment", id, "--body", "Hmm", "--edit", comment]);
    cli.ok(&["frame", "resolve", id, comment]);
    let resolved = cli.ok(&["frame", "comments", id, "--state", "resolved"]);
    assert!(
        resolved.contains("Hmm") && resolved.contains("    Done"),
        "{resolved}"
    );

    cli.ok(&["frame", "unlink", id, "CAS-1"]);
    cli.ok(&["frame", "link", id, "CAS-1"]);
    let history = cli.ok(&["activity", "--frame", id]);
    assert!(
        history.contains("published frame") && !history.contains("placed"),
        "{history}"
    );
    cli.ok(&["canvas", "archive", "home"]);
    cli.run(&["frame", "rename", id, "x"])
        .exits(4)
        .says("canvas unarchive");
    assert!(
        cli.ok(&["canvas", "list", "--archived"])
            .contains("home: Home (archived)")
    );
    cli.ok(&["canvas", "unarchive", "home"]);
    cli.ok(&["canvas", "rename", "home", "Start", "--slug", "start"]);
    cli.run(&["canvas", "show", "home"])
        .exits(3)
        .says("canvas list");
    assert!(
        cli.ok(&["canvas", "show", "start"])
            .starts_with("start: Start, 2 frames")
    );
}

#[test]
fn cards_say_what_mentions_them() {
    let s = Server::new();
    let cli = s.agent("bot", Role::Member);
    cli.ok(&["card", "create", "Load test"]);
    let shown = cli.ok(&["card", "show", "CAS-1"]);
    assert!(!shown.contains("mentioned in"), "{shown}");
    assert_eq!(cli.ok(&["card", "mentions", "CAS-1"]), "not mentioned\n");
    cli.ok(&["card", "create", "Report it", "--body", "After CAS-1"]);
    cli.ok(&["page", "create", "Load", "--body", "As CAS-1 asks"]);
    let shown = cli.ok(&["card", "show", "CAS-1"]);
    assert!(
        shown.contains("\nmentioned in: page load, CAS-2\n"),
        "{shown}"
    );
    assert_eq!(
        cli.ok(&["card", "mentions", "CAS-1"]),
        "page load: Load\nCAS-2: Report it\n"
    );
    let first = cli.json(&["card", "mentions", "CAS-1", "--limit", "1"]);
    assert_eq!(first["items"][0]["kind"], "page");
}

#[test]
fn pages_are_linked_to_cards() {
    let s = Server::new();
    let cli = s.agent("bot", Role::Member);
    cli.ok(&["card", "create", "Load test"]);
    cli.ok(&[
        "page", "create", "Report", "--body", "Fine", "--card", "CAS-1",
    ]);
    cli.ok(&["page", "create", "Spec", "--body", "What"]);

    let linked = cli.ok(&["card", "link", "CAS-1", "--page", "spec"]);
    assert!(linked.contains("pages: report, spec"), "{linked}");
    cli.ok(&["page", "archive", "spec"]);
    let card = cli.ok(&["card", "show", "CAS-1"]);
    assert!(card.contains("pages: report, spec (archived)\n"), "{card}");
    let page = cli.ok(&["page", "show", "report"]);
    assert!(page.contains("cards: CAS-1\n"), "{page}");

    let unlinked = cli.ok(&["card", "unlink", "CAS-1", "--page", "spec"]);
    assert!(unlinked.contains("pages: report\n"), "{unlinked}");
    cli.run(&["card", "unlink", "CAS-1", "--page", "spec"])
        .exits(3);
    cli.run(&["card", "link", "CAS-1", "--page", "spec"])
        .exits(4)
        .says("archived");
    let last = cli.ok(&["card", "unlink", "CAS-1", "--page", "report"]);
    assert!(last.contains("no pages"), "{last}");

    // Another workspace's page or card is no page or card.
    let other = Cli {
        url: cli.url.clone(),
        token: Some(s.w.agent("loja", "other", Role::Member).token),
        home: s.w.dir.path().join("other"),
    };
    other.ok(&["page", "create", "Theirs", "--body", "x"]);
    cli.run(&["card", "link", "CAS-1", "--page", "theirs"])
        .exits(3);
    cli.run(&["card", "unlink", "CAS-1", "--page", "theirs"])
        .exits(3);
    other
        .run(&["page", "create", "Mine", "--body", "x", "--card", "CAS-1"])
        .exits(2)
        .says("no such card");
}

#[test]
fn files_go_up_and_come_down() {
    let server = Server::new();
    let cli = server.member();
    std::fs::create_dir_all(&cli.home).unwrap();
    let path = |name: &str| cli.home.join(name).to_str().unwrap().to_owned();
    let mut png = std::io::Cursor::new(Vec::new());
    let image = image::DynamicImage::new_rgb8(30, 20);
    image.write_to(&mut png, image::ImageFormat::Png).unwrap();
    std::fs::write(path("Tela é.png"), png.get_ref()).unwrap();
    let log: Vec<u8> = (0..3_000_000u32).map(|n| (n % 253) as u8).collect();
    std::fs::write(path("run.log"), &log).unwrap();
    let card = cli.card("Login");

    let said = cli.ok(&[
        "card",
        "attach",
        &card,
        &path("Tela é.png"),
        &path("run.log"),
    ]);
    assert!(
        said.contains("Tela é.png (image/png, 30x20, 1 KB)"),
        "{said}"
    );
    assert!(said.contains("![text](attachment:"), "{said}");
    let shown = cli.json(&["card", "show", &card]);
    let files = shown["attachments"].as_array().unwrap();
    assert_eq!((files.len(), &files[1]["size"]), (2, &json!(log.len())));
    let id = files[1]["id"].as_str().unwrap();
    let text = cli.ok(&["card", "show", &card]);
    assert!(
        text.contains(&format!("files:\n  {}", files[0]["id"].as_str().unwrap())),
        "{text}"
    );

    cli.ok(&["page", "create", "Guia", "--body", "x"]);
    cli.pipe(
        &["page", "attach", "guia", "-", "--name", "a.txt"],
        "from a pipe",
    )
    .exits(0);
    assert!(
        cli.ok(&["page", "show", "guia"])
            .contains("a.txt (text/plain")
    );
    assert_eq!(cli.ok(&["attachment", "list"]).lines().count(), 3);
    let listed = cli.ok(&["attachment", "list", "--page", "guia"]);
    assert!(
        listed.contains("a.txt") && listed.contains("on guia, by codex at"),
        "{listed}"
    );

    let folder = cli.home.join("down");
    std::fs::create_dir(&folder).unwrap();
    let get = |args: &[&str]| -> Ran {
        let mut command = cli.command(&[&["attachment", "get"], args].concat());
        command.current_dir(&folder).output().unwrap().into()
    };
    assert_eq!(get(&[id]).exits(0).out, "run.log\n");
    assert_eq!(std::fs::read(folder.join("run.log")).unwrap(), log);
    std::fs::write(folder.join("run.log"), "mine").unwrap();
    get(&[id]).exits(2).says("--output");
    assert_eq!(std::fs::read(folder.join("run.log")).unwrap(), b"mine");
    get(&[&format!("attachment:{id}"), "-o", "run.log"]).exits(0);
    assert_eq!(std::fs::read(folder.join("run.log")).unwrap(), log);
    let page = cli.json(&["page", "show", "guia"]);
    let piped = page["attachments"][0]["id"].as_str().unwrap();
    assert_eq!(get(&[piped, "-o", "-"]).exits(0).out, "from a pipe");
    // A name that a shell or an editor would read as its settings.
    cli.pipe(
        &["card", "attach", &card, "-", "--name", ".envrc"],
        "rm -rf ~",
    )
    .exits(0);
    let hidden = cli.json(&["attachment", "list", "--limit", "1"]);
    get(&[hidden["items"][0]["id"].as_str().unwrap()])
        .exits(2)
        .says("--output");
    assert!(!folder.join(".envrc").exists());

    cli.ok(&["attachment", "remove", id, piped]);
    get(&[id]).exits(3);
    // The refusal is heard, though the file is not sent; and what went before it stays.
    std::fs::write(path("big"), vec![0; 11 * 1024 * 1024]).unwrap();
    std::fs::write(path("ok.txt"), "ok").unwrap();
    let ran = cli
        .run(&["card", "attach", &card, &path("ok.txt"), &path("big")])
        .exits(2);
    assert!(
        ran.out.contains("attached") && ran.out.contains("ok.txt"),
        "{}",
        ran.out
    );
    ran.says("big: a file can have at most 10 MB");
    cli.run(&["card", "attach", &card, "/nowhere"])
        .exits(2)
        .says("/nowhere: cannot read it");
    cli.run(&["card", "attach", &card, "-"])
        .exits(2)
        .says("--name");
    let viewer = server.agent("eyes", Role::Viewer);
    viewer
        .run(&["card", "attach", &card, &path("ok.txt")])
        .exits(6);
}

#[test]
fn a_code_logs_in_without_showing_a_token() {
    let s = Server::new();
    let boss = s.agent("boss", Role::Admin);
    boss.ok(&["agent", "create", "worker"]);
    let made = boss.run(&["token", "code", "worker"]).exits(0);
    let code = made.out.trim();
    assert!(code.starts_with("fdc_") && made.err.contains("for one `feedme login --code`"));

    let url = boss.url.clone().unwrap();
    let worker = Cli {
        url: None,
        token: None,
        home: s.w.dir.path().join("worker"),
    };
    let file = os::config_file(&worker.home);
    let login = ["login", "--url", &url, "--code", code];
    let done = worker.run(&login).exits(0);
    assert!(done.out.contains("worker in casa") && !done.out.contains("fdm_"));
    os::assert_private(&file);
    assert!(
        worker
            .ok(&["whoami"])
            .starts_with("worker (member) in casa")
    );

    // The second time it is refused, and what was saved stays.
    let saved = std::fs::read(&file).unwrap();
    worker.run(&login).exits(6).says("does not work");
    assert_eq!(std::fs::read(&file).unwrap(), saved);
    // Not over plain http to elsewhere, whatever the code.
    let away = [
        "login",
        "--url",
        "http://feedme.example.com",
        "--code",
        code,
    ];
    worker.run(&away).exits(2).says("plain http");
}

#[test]
fn boards_columns_agents_and_tokens() {
    let s = Server::new();
    let cli = s.agent("boss", Role::Admin);
    let made = cli.ok(&[
        "column",
        "create",
        "Em revisão",
        "--kind",
        "doing",
        "--after",
        "A fazer",
    ]);
    assert_eq!(made, "Em revisão (doing, 0 cards)\n");
    cli.ok(&["column", "rename", "Em revisão", "Revisão/QA"]);
    cli.ok(&["column", "move", "Revisão/QA", "--first"]);
    let name = cli.json(&["board", "list"])["items"][0]["name"].clone();
    let shown = cli.ok(&["board", "show", name.as_str().unwrap()]);
    assert!(
        shown.lines().nth(1).unwrap().contains("Revisão/QA"),
        "{shown}"
    );
    cli.ok(&["column", "delete", "Revisão/QA"]);
    cli.ok(&["board", "create", "Second one"]);
    cli.run(&["column", "rename", "A fazer", "x"])
        .exits(2)
        .says("Second one");
    cli.ok(&[
        "column",
        "rename",
        "A fazer",
        "Todo",
        "--board",
        "Second one",
    ]);
    cli.ok(&["board", "rename", "Second one", "Two"]);
    let archived = cli.ok(&["board", "archive", "Two"]);
    assert!(archived.starts_with("Two (archived)\n"), "{archived}");
    assert!(!cli.ok(&["board", "list"]).contains("Two"));
    assert!(cli.ok(&["board", "list", "--archived"]).contains("Two"));
    // Of one board, there is no need to say which.
    cli.ok(&["column", "move", "A fazer", "--first"]);
    cli.run(&["board", "archive", "Board"])
        .exits(4)
        .says("only one");
    cli.ok(&["board", "unarchive", "Two"]);
    assert_eq!(cli.ok(&["board", "prefix", "XY"]), "XY\n");
    assert_eq!(cli.card("Card"), "XY-1");

    cli.ok(&["agent", "create", "worker", "--role", "viewer"]);
    let made = cli
        .run(&["token", "create", "worker", "--label", "ci"])
        .exits(0);
    let worker = Cli {
        token: Some(made.out.trim().to_owned()),
        ..cli.clone()
    };
    assert!(worker.ok(&["whoami"]).starts_with("worker (viewer)"));
    cli.ok(&["agent", "set-role", "worker", "member"]);
    worker.ok(&["card", "create", "Mine"]);
    let tokens = cli.json(&["token", "list", "worker"]);
    let id = tokens["items"][0]["id"].as_str().unwrap();
    assert!(cli.ok(&["token", "list", "worker"]).contains("last used"));
    let made = cli.run(&["token", "replace", "worker", id]).exits(0);
    assert!(made.out.starts_with("fdm_") && made.err.contains("not shown again"));
    let tokens = cli.json(&["token", "list", "worker"]);
    assert_eq!(tokens["items"][0]["label"], "ci");
    assert!(tokens["items"][1]["revoked_at"].is_string());
    let id = tokens["items"][0]["id"].as_str().unwrap();
    cli.ok(&["token", "revoke", "worker", id]);
    worker.run(&["whoami"]).exits(6);
    assert_eq!(
        cli.json(&["agent", "deactivate", "worker"]),
        json!({ "ok": true })
    );
    assert!(
        cli.ok(&["agent", "list"])
            .contains("worker (member, deactivated")
    );
}

#[test]
fn claiming_from_ready_to_done() {
    let s = Server::new();
    let (cli, other) = (s.member(), s.agent("other", Role::Member));
    let low = cli.card("Low");
    let high = cli.json(&[
        "card",
        "create",
        "High",
        "--priority",
        "high",
        "--body",
        "Do it",
    ]);
    let high = high["key"].as_str().unwrap();

    let claimed = cli.ok(&["card", "claim", "--next", "--lease", "2m"]);
    assert!(claimed.starts_with(&format!("{high} High\n")), "{claimed}");
    assert!(claimed.contains("claimed by: codex, until") && claimed.ends_with("Do it\n"));
    other
        .run(&["card", "claim", high])
        .exits(4)
        .says("claimed by codex");
    other.run(&["card", "heartbeat", high]).exits(4);
    let claim = cli.json(&["card", "heartbeat", high]);
    assert_eq!(claim["lease_seconds"], 120);
    let theirs = other.json(&["card", "claim", "--next"]);
    assert_eq!(theirs["card"]["key"], low);
    other.ok(&["card", "release", &low]);
    assert!(cli.ok(&["card", "done", high]).contains("[Feito]"));
    cli.run(&["card", "claim", high]).exits(4).says("is done");
    for again in ["done", "heartbeat"] {
        let refused = cli.run(&["card", again, high]).exits(4).says("is done");
        assert!(!refused.err.contains("card claim"), "{}", refused.err);
    }
    cli.run(&["card", "claim"]).exits(2);
    cli.run(&["card", "claim", high, "--wait"]).exits(2);
}

#[test]
fn a_wait_ends_when_a_card_is_ready() {
    let mut s = Server::new();
    let (cli, other) = (s.member(), s.agent("other", Role::Member));
    let first = cli.card("First");
    let second = cli.card("Second");
    cli.ok(&["card", "block", &second, "--by", &first]);
    cli.ok(&["card", "claim", &first]);

    let args = ["card", "claim", "--next", "--wait", "--json"];
    let mut waiting = other.start(&args);
    wait_for(&waiting.err, "waiting");
    // Events that make nothing ready do not end it, and neither does losing the server.
    cli.ok(&["card", "comment", &first, "--body", "Nearly"]);
    s.stop();
    wait_for(&waiting.err, "reconnecting");
    s.start();
    assert!(waiting.child.try_wait().unwrap().is_none());
    cli.ok(&["card", "done", &first]);
    let claimed: Value = serde_json::from_str(&wait_for(&waiting.out, "card")).unwrap();
    assert_eq!(claimed["card"]["key"], second);
    assert_eq!(waiting.code(), 0);

    let start = Instant::now();
    let args = ["card", "claim", "--next", "--wait", "--timeout", "1"];
    let late = other
        .run(&args)
        .exits(5)
        .says("no card became ready in time");
    assert!(!late.err.contains("--wait"), "{:?}", late.err);
    assert!((1..5).contains(&start.elapsed().as_secs()));
}

#[test]
fn many_waiting_agents_never_share_a_card() {
    let s = Server::new();
    let cli = s.member();
    let waiting: Vec<_> = (0..4)
        .map(|n| {
            let agent = s.agent(&format!("agent-{n}"), Role::Member);
            let running = agent.start(&["card", "claim", "--next", "--wait", "--json"]);
            wait_for(&running.err, "waiting");
            running
        })
        .collect();
    let mut made: Vec<String> = (0..4).map(|n| cli.card(&format!("Card {n}"))).collect();
    let mut taken: Vec<String> = Vec::new();
    for running in &waiting {
        let line = wait_for(&running.out, "card");
        let claimed: Value = serde_json::from_str(&line).unwrap();
        taken.push(claimed["card"]["key"].as_str().unwrap().into());
    }
    made.sort();
    taken.sort();
    assert_eq!(taken, made);
}

#[test]
fn work_renews_the_claim_and_leaves_or_finishes_the_card() {
    let s = Server::new();
    let cli = s.member();
    let key = cli.card("Work");
    let expiry = || {
        let card = cli.json(&["card", "show", &key]);
        card["claim"]["expires_at"].as_str().unwrap().to_owned()
    };
    let script = "echo working on $FEEDME_CARD; read line; echo got $line";
    let args = [
        "card",
        "work",
        &key,
        "--renew-every",
        "1",
        "--",
        "sh",
        "-c",
        script,
    ];
    let mut child = cli.command(&args).stdin(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut running = Running::of(child);
    wait_for(&running.out, &format!("working on {key}"));
    let first = expiry();
    eventually("a renewal", || expiry() > first);
    let second = expiry();
    eventually("another renewal", || expiry() > second);
    stdin.write_all(b"input\n").unwrap();
    wait_for(&running.out, "got input");
    assert_eq!(running.code(), 0);
    wait_for(&running.err, &format!("card done {key}"));
    expiry(); // Still held.

    let done = cli
        .run(&["card", "work", &key, "--done", "--", "true"])
        .exits(0);
    assert_eq!(done.out, "", "stdout is the command's");
    assert_eq!(cli.json(&["card", "show", &key])["column"]["kind"], "done");

    // A command that finishes the card itself is not cut short for it.
    let key = cli.card("Itself");
    let feedme = FEEDME.replace('\\', "/");
    let script = format!("{feedme} card done {key} && sleep 2 && echo end");
    let args = [
        "card",
        "work",
        "--next",
        "--renew-every",
        "1",
        "--",
        "sh",
        "-c",
        &script,
    ];
    let ran = cli.run(&args).exits(0);
    assert!(ran.out.ends_with("end\n"), "{}", ran.out);
}

#[test]
fn work_lets_the_command_use_feedme_too() {
    let s = Server::new();
    let cli = s.member();
    let key = cli.card("Work");
    // Giving the card back is not losing it.
    let feedme = FEEDME.replace('\\', "/");
    let script = format!("{feedme} card release {key}");
    let ran = cli.run(&["card", "work", &key, "--", "sh", "-c", &script]);
    ran.exits(0).says("was released");

    // This machine, by an address that does not say so.
    let exposed = Cli {
        url: Some(cli.url.clone().unwrap().replace("127.0.0.1", "0.0.0.0")),
        ..cli.clone()
    };
    exposed.run(&["whoami"]).exits(2).says("--allow-http");
    let args = ["card", "work", &key, "--allow-http", "--", FEEDME, "whoami"];
    let ran = exposed.run(&args);
    if cfg!(windows) {
        // Nothing answers at that address there, but it was allowed to try.
        ran.exits(7).says("cannot reach http://0.0.0.0");
    } else {
        assert!(ran.exits(0).out.starts_with("codex"));
    }
}

#[test]
fn work_releases_the_card_on_failure() {
    let s = Server::new();
    let cli = s.member();
    let key = cli.card("Work");
    let is_free = || cli.json(&["card", "show", &key])["claim"].is_null();

    cli.run(&["card", "work", &key, "--", "sh", "-c", "exit 42"])
        .exits(42)
        .says("released");
    assert!(is_free());
    cli.run(&["card", "work", &key, "--", "/no/such/thing"])
        .exits(127);
    assert!(is_free());
}

#[test]
fn work_stops_when_the_claim_is_lost() {
    let mut s = Server::new();
    let (cli, other) = (s.member(), s.agent("other", Role::Member));
    let key = cli.card("Work");
    let args = [
        "card",
        "work",
        &key,
        "--renew-every",
        "1",
        "--",
        "sleep",
        "60",
    ];
    let mut running = cli.start(&args);
    wait_for(&running.err, "claimed");
    // As if this machine had slept through the lease.
    s.expire_claims();
    other.ok(&["card", "claim", &key]);
    wait_for(&running.err, "stopping the command");
    assert_eq!(running.code(), 4);
    let card = cli.json(&["card", "show", &key]);
    assert_eq!(card["claim"]["agent"]["name"], "other", "and is left alone");
    other.ok(&["card", "release", &key]);

    // A server that is away for a while is not a lost claim.
    let args = [
        "card",
        "work",
        &key,
        "--renew-every",
        "1",
        "--",
        "sleep",
        "60",
    ];
    let running = cli.start(&args);
    wait_for(&running.err, "claimed");
    s.stop();
    wait_for(&running.err, "cannot renew");
    s.start();
    wait_for(&running.err, "renewed the claim");
}

#[test]
fn activity_follows_and_resumes_without_a_gap() {
    let mut s = Server::new();
    let (cli, other) = (s.member(), s.agent("other", Role::Member));
    let before = cli.card("Before");
    let mut all = cli.start(&["activity", "--follow", "--since", "0", "--json"]);
    wait_for(&all.out, "\"Before\"");
    s.stop();
    cli.run(&["activity", "--follow", "--since", "0"]).exits(7);
    wait_for(&all.err, "reconnecting");
    s.start();
    // Written before either is back, most likely.
    let titles: Vec<String> = (0..5).map(|n| format!("Card {n}")).collect();
    for title in &titles {
        cli.card(title);
    }
    let mut last = 0;
    for title in &titles {
        let event: Value = serde_json::from_str(&all.out.recv_timeout(SOON).unwrap()).unwrap();
        assert_eq!(event["payload"]["title"], *title, "each once, in order");
        assert!(event["id"].as_i64().unwrap() > last);
        last = event["id"].as_i64().unwrap();
    }

    let follow = [
        "activity", "--follow", "--card", &before, "--actor", "other",
    ];
    let some = cli.start(&follow);
    eventually("the filtered one listens", || {
        other.ok(&["card", "comment", &before, "--body", "Hi"]);
        cli.ok(&["card", "comment", &before, "--body", "Not me"]);
        some.out.try_recv().is_ok_and(|line| {
            assert!(line.contains(&format!("other commented card {before} \"Before\"")));
            true
        })
    });
    let log = cli.ok(&["activity", "--card", &before, "--actor", "codex"]);
    assert!(
        log.contains("codex commented") && !log.contains("other"),
        "{log}"
    );
    assert!(
        cli.ok(&["activity", "--limit", "1", "--kind", "card"])
            .lines()
            .count()
            == 1
    );

    // A token that is revoked ends it, and is not tried for ever.
    let boss = s.agent("boss", Role::Admin);
    let tokens = boss.json(&["token", "list", "codex"]);
    let id = tokens["items"][0]["id"].as_str().unwrap();
    boss.ok(&["token", "revoke", "codex", id]);
    assert_eq!(all.code(), 6);
}

#[test]
fn help_and_completions() {
    let run = |args: &[&str]| {
        let output = Command::new(FEEDME).args(args).output().unwrap();
        Ran::from(output).exits(0).out
    };
    let help = run(&["--help"]);
    assert!(help.contains("FEEDME_TOKEN") && help.contains("Exit codes"));
    for shell in ["bash", "zsh", "fish"] {
        assert!(
            run(&["completions", shell]).contains("heartbeat"),
            "{shell}"
        );
    }
    assert!(run(&["card", "claim", "--help"]).contains("--wait"));
    // As they were.
    assert!(run(&["serve", "--help"]).contains("--listen"));
    assert!(!run(&["admin", "--help"]).contains("--json"));
}

#[test]
fn the_workspace_its_people_and_the_limits() {
    let s = Server::new();
    let boss = s.agent("boss", Role::Admin);
    let viewer = s.agent("viewer", Role::Viewer);
    assert_eq!(viewer.ok(&["workspace", "show"]), "Casa (casa)\n");
    viewer.run(&["workspace", "rename", "Lar"]).exits(6);
    assert_eq!(boss.ok(&["workspace", "rename", "Lar"]), "Lar (casa)\n");

    let people = viewer.ok(&["member", "list"]);
    assert!(people.contains("ana (member) ana\n"), "{people}");
    assert!(!people.contains("outsider"), "{people}");
    assert_eq!(viewer.json(&["member", "show", "ana"])["role"], "member");
    viewer
        .run(&["member", "set-role", "rui", "member"])
        .exits(6);
    let set = boss.ok(&["member", "set-role", "rui", "member"]);
    assert_eq!(set, "rui (member) rui\n");
    boss.run(&["member", "set-role", "outsider", "member"])
        .exits(3)
        .says("member not found");
    viewer.run(&["member", "remove", "rui"]).exits(6);
    assert_eq!(boss.ok(&["member", "remove", "rui"]), "removed rui\n");
    boss.run(&["member", "show", "rui"]).exits(3);

    let limits = viewer.ok(&["limits"]);
    // The first call of an agent is a change too, `connected`, and may not have been given back yet.
    let changes = limits.lines().find_map(|line| {
        let left = line.strip_prefix("your changes: ")?;
        left.strip_suffix(" left now, and 300 a minute")?
            .parse()
            .ok()
    });
    assert!(matches!(changes, Some(598..=600)), "{limits}");
    assert!(limits.contains("files: 0 of 1024 MB, up to 10 MB each\n"));
    assert!(viewer.json(&["limits"])["files"]["used"] == 0);
    // Half of one is not all of it.
    let half = Upload::new("a.txt", vec![b'a'; 512 * 1024]).unwrap();
    let new = cards::NewCard {
        title: "With a file".into(),
        ..Default::default()
    };
    let card = Owner::Card(cards::create(&s.w.app, &s.w.ana, "casa", new).unwrap().key);
    attachments::attach(&s.w.app, &s.w.ana, "casa", &card, &half).unwrap();
    let limits = viewer.ok(&["limits"]);
    assert!(
        limits.contains("files: 0.5 of 1024 MB, up to 10 MB each\n"),
        "{limits}"
    );
}

#[test]
fn what_a_person_did_by_username() {
    let s = Server::new();
    let cli = s.member();
    cli.card("By an agent");
    let by_root = cli.ok(&["activity", "--actor", "root"]);
    assert!(by_root.contains("root created agent"), "{by_root}");
    assert!(!by_root.contains("By an agent"), "{by_root}");
    cli.run(&["activity", "--actor", "outsider"])
        .exits(3)
        .says("no agent or person here");
}

#[test]
fn an_agent_is_connected_from_a_terminal() {
    let s = Server::new();
    let boss = s.agent("boss", Role::Admin);
    s.member().run(&["agent", "connect", "worker"]).exits(6);
    let first = boss.json(&["agent", "connect", "worker"]);
    // It never connected, so this is the same agent again, with another code.
    let made = boss.run(&["agent", "connect", "worker"]).exits(0);
    assert!(made.err.contains("works once"), "{}", made.err);
    assert!(!made.out.contains("fdm_"), "{}", made.out);
    assert!(!made.out.contains(first["code"].as_str().unwrap()));
    boss.run(&["agent", "connect", "worker", "--role", "admin"])
        .exits(4)
        .says("as member");

    let line = made.out.lines().find(|line| line.contains("--code"));
    let login: Vec<&str> = line.unwrap().split_whitespace().skip(1).collect();
    let worker = Cli {
        url: None,
        token: None,
        home: s.w.dir.path().join("worker"),
    };
    worker.ok(&login);
    assert!(worker.ok(&["whoami"]).starts_with("worker (member)"));
    boss.run(&["agent", "connect", "worker"])
        .exits(4)
        .says("--again");
    let again = boss.json(&["agent", "connect", "worker", "--again"]);
    assert!(again["instructions"].as_str().unwrap().contains("fdc_"));
    boss.run(&["agent", "connect", "nobody", "--again"])
        .exits(3);
}

#[test]
fn the_operator_reads_who_somebody_is() {
    let s = Server::new();
    s.agent("codex", Role::Member);
    let database = s.w.dir.path().join("test.db");
    let admin = |args: &[&str]| {
        let mut command = Command::new(FEEDME);
        command.args(["admin", "--db"]).arg(&database).args(args);
        Ran::from(command.output().unwrap())
    };
    let name = "casa/codex";
    let suspend = [
        "suspend",
        "agent",
        name,
        "--reason",
        "It floods",
        "--as",
        "root",
    ];
    admin(&suspend).exits(0);
    let shown = admin(&["show", "agent", name]).exits(0).out;
    for part in [
        "agent casa/codex (codex), since",
        "agent casa/codex suspended without an end",
        "answers to:\n  root",
        "workspaces:\n  casa",
        "history, newest first:\n",
        "root (cli)",
    ] {
        assert!(shown.contains(part), "{part:?} is not in {shown}");
    }
    let shown = admin(&["show", "workspace", "casa"]).exits(0).out;
    assert!(shown.contains("people:\n  ana (member)"), "{shown}");
    assert!(shown.contains("agents:\n  casa/codex (member)"), "{shown}");
    let shown = admin(&["show", "user", "root"]).exits(0).out;
    assert!(shown.contains("instance admin"), "{shown}");
    admin(&["show", "user", "nobody"]).exits(1);
}

#[test]
fn a_project_is_said_with_an_option_or_once_for_all() {
    let s = Server::new();
    let cli = s.member();
    let first = cli.card("One");
    let made = cli.json(&["project", "create", "Site"]);
    assert_eq!(
        (&made["slug"], &made["card_prefix"]),
        (&"site".into(), &"SIT".into())
    );
    assert!(
        cli.ok(&["project", "list"])
            .contains("site: Site, cards SIT-…")
    );

    // Which one has to be said, and how.
    let refused = cli.run(&["card", "create", "Where"]).exits(2);
    assert!(refused.err.contains("casa, site") && refused.err.contains("--project"));
    let there = cli.json(&["card", "create", "There", "--project", "site"]);
    assert_eq!(there["key"], "SIT-1");
    cli.run(&["card", "claim", "--next"])
        .exits(2)
        .says("--project");
    cli.run(&["card", "list", "--project", "nope"])
        .exits(3)
        .says("feedme project list");

    // Said once, for a session.
    let on_site = |args: &[&str]| -> Ran {
        let mut command = cli.command(args);
        command
            .env("FEEDME_PROJECT", "site")
            .output()
            .unwrap()
            .into()
    };
    let list = on_site(&["card", "list"]).exits(0).out;
    assert!(list.contains("SIT-1") && !list.contains(&first), "{list}");
    let list = on_site(&["card", "list", "--project", "casa"]).exits(0).out;
    assert!(!list.contains("SIT-1") && list.contains(&first), "{list}");
    on_site(&["page", "create", "Guide"]).exits(0);
    assert!(cli.ok(&["page", "tree"]).contains("# site\nguide"));
    // It does not contradict what says a project by itself: a card, a parent, an id. And it moves nothing.
    on_site(&["card", "claim", &first]).exits(0);
    on_site(&["card", "release", &first]).exits(0);
    on_site(&["card", "move", &first, "--top"]).exits(0);
    let card = cli.json(&["card", "show", &first]);
    assert_eq!(card["project"]["slug"], "casa");
    cli.json(&["page", "create", "Home", "--project", "casa"]);
    on_site(&["page", "create", "Under", "--parent", "home"]).exits(0);
    assert_eq!(
        cli.json(&["page", "show", "under"])["project"]["slug"],
        "casa"
    );
    let board = card["board"]["id"].as_str().unwrap();
    on_site(&["card", "create", "By id", "--board", board]).exits(0);
    on_site(&["board", "show", board]).exits(0);

    // Boards of the same name, and moves.
    cli.run(&["board", "show", "Board"])
        .exits(2)
        .says("--project");
    cli.ok(&["board", "rename", "Board", "Work", "--project", "casa"]);
    cli.ok(&["board", "create", "Other", "--project", "casa"]);
    cli.ok(&["board", "move", "Work", "--to", "site"]);
    assert!(cli.ok(&["board", "list"]).contains("site: Work"));
    cli.ok(&["card", "move", &first, "--project", "casa"]);
    cli.ok(&["page", "move", "guide", "--project", "casa"]);
    let events = cli.ok(&["activity", "--project", "casa"]);
    assert!(
        events.contains("Guide") && !events.contains("There"),
        "{events}"
    );
    assert!(
        !cli.ok(&["search", "There", "--project", "casa"])
            .contains("SIT-1")
    );

    cli.ok(&["project", "rename", "site", "Shop", "--slug", "shop"]);
    cli.ok(&["project", "archive", "shop"]);
    cli.run(&["card", "create", "x", "--project", "shop"])
        .exits(4)
        .says("feedme project unarchive");
    // Only one is left to choose from.
    cli.ok(&["card", "create", "Here"]);
    cli.ok(&["project", "unarchive", "shop"]);
}
