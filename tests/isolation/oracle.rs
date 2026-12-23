//! Asking, and judging the answer.

use std::collections::{BTreeMap, HashSet};
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, Response, header};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::process::Command;
use tower::ServiceExt;

use crate::inventory::{self, Operation, Param, Place, Shape, Surface};
use crate::meaning::{Meaning, Values};
use crate::sides::{self, Caller, Copy, Credential, Rows, SECRET, Side, Template, is_id};

/// Accounts belong to the instance: an admin adds an existing user by name (docs/api.md). Goes away
/// with invitations.
const ADDS_AN_ACCOUNT: (&str, &str) =
    ("PUT /api/v1/workspaces/{ws}/members/{username}", "username");

/// Order is not compared yet: it will be once each workspace has its own file.
const SEARCHES: [&str; 3] = [
    "GET /api/v1/workspaces/{ws}/search",
    "GET /w/{ws}/search",
    "search",
];

/// The parameters of commands that are not tried one by one, and why. Any other is.
const ELSEWHERE: [(&str, &str); 16] = [
    // Where on the caller's own disk it goes.
    ("attachment get", "output"),
    // They go on until something happens: `commands_that_wait`.
    ("activity", "follow"),
    ("activity", "since"),
    ("card claim", "wait"),
    ("card claim", "timeout"),
    ("card work", "wait"),
    ("card work", "timeout"),
    // A file on the caller's own disk, with the text that `--body` and the like give.
    ("card create", "body_file"),
    ("card edit", "body_file"),
    ("card comment", "body_file"),
    ("page create", "body_file"),
    ("page edit", "body_file"),
    ("page append", "body_file"),
    ("page section", "body_file"),
    ("page replace", "old_file"),
    ("page replace", "new_file"),
];

// ---- Asking ----

#[derive(Debug, Clone)]
pub struct Answer {
    /// Of HTTP, or the exit code of a command, or whether a tool refused.
    pub status: u16,
    pub ok: bool,
    pub headers: String,
    pub body: String,
}

pub async fn call(copy: &Copy, caller: &Caller, op: &Operation, values: &Values) -> Answer {
    match &op.surface {
        Surface::Http { .. } => read(send(copy, caller, op, values).await).await,
        Surface::Tool => {
            let request = json!({ "name": op.base, "arguments": values });
            let mut answer = rpc(copy, caller, "tools/call", request).await;
            if let Ok(message) = serde_json::from_str::<Value>(&answer.body) {
                answer.ok &= message["result"]["isError"] == json!(false)
                    || (message["result"].is_object() && message["result"]["isError"].is_null());
                if let Some(text) = message["result"]["content"][0]["text"].as_str() {
                    answer.body = text.to_owned();
                }
            }
            answer
        }
        Surface::Command => {
            let url = serve(copy).await;
            let mut args: Vec<String> = op.base.split(' ').map(str::to_owned).collect();
            args.push("--json".into());
            let (mut positional, mut last) = (Vec::new(), Vec::new());
            for param in &op.params {
                let Some(value) = values.get(&param.name) else {
                    continue;
                };
                let value = value.as_array().map_or(value, |list| &list[0]);
                let flag = format!("--{}", param.name.replace('_', "-"));
                match param.place {
                    // What `card work` runs.
                    Place::Positional if param.name == "command" => {
                        last = vec!["--".to_owned(), plain(value)];
                    }
                    Place::Positional => positional.push(plain(value)),
                    _ if *value == json!(true) => args.push(flag),
                    _ if *value == json!(false) => {}
                    _ => args.extend([flag, plain(value)]),
                }
            }
            args.extend(positional);
            args.extend(last);
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let ran = command(url, caller, &args).output();
            let ran = tokio::time::timeout(Duration::from_secs(20), ran).await;
            let ran = ran
                .unwrap_or_else(|_| panic!("{args:?} does not end"))
                .unwrap();
            let code = ran.status.code().expect("it was not killed");
            let body =
                [ran.stdout, ran.stderr].map(|text| String::from_utf8_lossy(&text).into_owned());
            Answer {
                status: code as u16,
                ok: code == 0,
                headers: String::new(),
                body: body.join("\n").replace(url, "http://server"),
            }
        }
    }
}

const BOUNDARY: &str = "between-the-fields";

/// A form as a browser sends it once there is a file, which comes after the token.
fn with_an_image(mut form: Vec<(&str, String)>) -> Vec<u8> {
    form.reverse();
    let mut body = Vec::new();
    for (name, value) in form {
        let field = format!(
            "--{BOUNDARY}\r\ncontent-disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        );
        body.extend(field.into_bytes());
    }
    let head = "content-disposition: form-data; name=\"images\"; filename=\"a.png\"\r\ncontent-type: image/png";
    body.extend(format!("--{BOUNDARY}\r\n{head}\r\n\r\n").into_bytes());
    body.extend(sides::image("new", 20));
    body.extend(format!("\r\n--{BOUNDARY}--\r\n").into_bytes());
    body
}

fn sent_as(param: &Param) -> &str {
    param.name.strip_prefix("form.").unwrap_or(&param.name)
}

/// A value as it is written in an address or on a command line.
fn plain(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

pub async fn send(copy: &Copy, caller: &Caller, op: &Operation, values: &Values) -> Response<Body> {
    let Surface::Http { method, path } = &op.surface else {
        panic!("{} is no route", op.name)
    };
    let mut path = path.clone();
    let (mut query, mut form, mut object) = (Vec::new(), Vec::new(), json!({}));
    let mut request = Request::builder()
        .method(method.as_str())
        .header(header::HOST, "feedme.example.com");
    let (mut raw, mut image) = (None, false);
    for param in &op.params {
        let Some(value) = values.get(&param.name) else {
            continue;
        };
        match param.place {
            Place::Path => {
                let encoded = serde_urlencoded::to_string([("", plain(value))]).unwrap();
                let encoded = encoded[1..].replace('+', "%20");
                path = path.replace(&format!("{{{}}}", param.name), &encoded);
            }
            Place::Query => query.push((&param.name, plain(value))),
            Place::Header => request = request.header(&param.name, plain(value)),
            Place::Form => form.push((sent_as(param), plain(value))),
            Place::Raw => raw = Some(plain(value)),
            Place::Image => image = true,
            _ => object[sent_as(param)] = value.clone(),
        }
    }
    if !query.is_empty() {
        path = format!("{path}?{}", serde_urlencoded::to_string(query).unwrap());
    }
    request = match &caller.credential {
        Credential::Token(token) => {
            request.header(header::AUTHORIZATION, format!("Bearer {token}"))
        }
        // The second is behind the token of the login form.
        Credential::Session(secret) => request.header(
            header::COOKIE,
            format!("feedme_session={secret}; feedme_login={secret}"),
        ),
    };
    let body = match (&caller.credential, raw) {
        (_, Some(raw)) => raw,
        (Credential::Token(_), _) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            object.to_string()
        }
        (Credential::Session(secret), _) => {
            request = request.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
            let csrf = URL_SAFE_NO_PAD.encode(Sha256::digest(format!("csrf:{secret}")));
            form.push(("csrf", csrf));
            serde_urlencoded::to_string(&form).unwrap()
        }
    };
    let body = match image {
        true => {
            let kind = format!("multipart/form-data; boundary={BOUNDARY}");
            let kind = header::HeaderValue::from_str(&kind).unwrap();
            let headers = request.headers_mut().unwrap();
            headers.insert(header::CONTENT_TYPE, kind);
            with_an_image(form)
        }
        false => body.into(),
    };
    let body = if method == "GET" {
        Body::empty()
    } else {
        Body::from(body)
    };
    let request = request.uri(path).body(body).unwrap();
    copy.router.clone().oneshot(request).await.unwrap()
}

pub fn is_stream(response: &Response<Body>) -> bool {
    let kind = response.headers().get(header::CONTENT_TYPE);
    kind.is_some_and(|kind| kind.as_bytes().starts_with(b"text/event-stream"))
}

/// Of a stream, what it has to say at first: it pings once it has sent what there was.
async fn read(response: Response<Body>) -> Answer {
    let stream = is_stream(&response);
    let (parts, mut body) = response.into_parts();
    let mut bytes = Vec::new();
    while !(stream && String::from_utf8_lossy(&bytes).contains(": ping")) {
        let frame = tokio::time::timeout(Duration::from_secs(10), body.frame());
        match frame.await.expect("an answer that goes on") {
            Some(frame) => bytes.extend(frame.unwrap().into_data().unwrap_or_default()),
            None => break,
        }
    }
    let headers = parts.headers.iter();
    let headers = headers.filter(|(name, _)| *name != header::CONTENT_LENGTH);
    let line = |(name, value): (&header::HeaderName, &header::HeaderValue)| {
        let value = String::from_utf8_lossy(value.as_bytes());
        // Of a cookie, `Max-Age` says the same.
        format!("{name}: {}\n", value.split("; Expires=").next().unwrap())
    };
    Answer {
        status: parts.status.as_u16(),
        ok: parts.status.is_success() || parts.status.is_redirection(),
        headers: headers.map(line).collect(),
        body: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

pub async fn rpc(copy: &Copy, caller: &Caller, method: &str, params: Value) -> Answer {
    let Credential::Token(token) = &caller.credential else {
        panic!("only agents use tools")
    };
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let request = Request::post("/mcp")
        .header(header::HOST, "feedme.example.com")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    read(copy.router.clone().oneshot(request).await.unwrap()).await
}

/// Serves a copy on a port, for the commands, until the runtime ends.
pub async fn serve(copy: &Copy) -> &str {
    let start = || async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let router = copy.router.clone();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        url
    };
    copy.url.get_or_init(start).await
}

pub fn command(url: &str, caller: &Caller, args: &[&str]) -> Command {
    let Credential::Token(token) = &caller.credential else {
        panic!("only agents use commands")
    };
    let mut command = Command::new(env!("CARGO_BIN_EXE_feedme"));
    command
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("FEEDME_URL", url)
        .env("FEEDME_TOKEN", token)
        .env("FEEDME_CONFIG", "/nonexistent/feedme.json")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// One cursor of each kind, from every list of the API as this side's admin sees it.
pub async fn cursors(copy: &Copy, side: &Side) -> Vec<String> {
    let mut found: Vec<(Vec<bool>, String)> = Vec::new();
    for op in inventory::routes(&copy.router) {
        if !op.is_api() || !op.reads() || !op.takes("cursor") {
            continue;
        }
        let mut request = Meaning { op: &op, side }.request(None);
        request.insert("limit".into(), json!(1));
        if op.takes("q") {
            request.insert("q".into(), json!("shared"));
        }
        let answer = call(copy, &side.agents["admin"], &op, &request).await;
        let answer: Value = serde_json::from_str(&answer.body).unwrap();
        if let Some(cursor) = answer["next_cursor"].as_str() {
            let inside = decoded(cursor).expect("a cursor of page.rs");
            let kind = match &inside {
                Value::Array(parts) => parts.iter().map(Value::is_string).collect(),
                one => vec![one.is_string()],
            };
            // Texts are kept all: they are slugs, names and ids, of different things.
            if kind.contains(&true) || !found.iter().any(|(other, _)| *other == kind) {
                found.push((kind, cursor.to_owned()));
            }
        }
    }
    // Of the tree, for a tool.
    found.push((Vec::new(), "1".into()));
    found.into_iter().map(|(_, cursor)| cursor).collect()
}

/// Where a list goes on: in JSON, in a link, or in the words of a tool.
fn next_cursor(body: &str) -> Option<String> {
    // A page has its own address in it, before the list.
    let body = match body.starts_with("<!DOCTYPE") {
        true => body.rsplit_once("</ol>")?.1,
        false => body,
    };
    let after = body
        .split_once("\"next_cursor\":\"")
        .or_else(|| body.split_once("cursor="))?
        .1;
    let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_')));
    Some(after[..end.unwrap_or(after.len())].to_owned())
}

/// What is inside a cursor (src/page.rs), if this is one.
fn decoded(run: &str) -> Option<Value> {
    let bytes = URL_SAFE_NO_PAD.decode(run).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    (value.is_string() || value.is_array() || value.is_number()).then_some(value)
}

// ---- Judging ----

/// `text` in runs of the characters that ids, names and cursors are made of, each replaced.
fn map_runs(text: &str, mut replace: impl FnMut(&str) -> Option<String>) -> String {
    let inside = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    // The search marks what it found, in the middle of a name too.
    let text = text.replace("<mark>", "").replace("</mark>", "");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while !rest.is_empty() {
        let end = rest.find(|c| !inside(c)).unwrap_or(rest.len());
        let (run, after) = rest.split_at(end);
        match replace(run).filter(|_| !run.is_empty()) {
            Some(other) => out.push_str(&other),
            None => out.push_str(run),
        }
        let other = after.find(inside).unwrap_or(after.len());
        out.push_str(&after[..other]);
        rest = &after[other..];
    }
    out
}

/// With the cursors opened, so that nothing hides in them.
fn opened(text: &str) -> String {
    map_runs(text, |run| {
        let inside = decoded(run)?;
        // A word may happen to be a number in base64.
        (!inside.is_number()).then(|| inside.to_string())
    })
}

/// An answer without what differs from one time to the next: new ids and secrets, and the time.
fn settled(text: &str, known: &HashSet<String>) -> String {
    let text = map_runs(&opened(text), |run| {
        // `id="comment-…"`.
        let id = run
            .len()
            .checked_sub(36)
            .and_then(|at| run.split_at_checked(at));
        if let Some((before, id)) = id
            && is_id(id)
        {
            return (!known.contains(id)).then(|| format!("{before}<id>"));
        }
        let digits = run.bytes().all(|b| b.is_ascii_digit());
        if run.len() == 64 {
            // Of the bytes of a file, which are the same wherever somebody has them.
            Some("<sum>".into())
        } else if known.contains(run) {
            None
        } else if run.len() == 12
            && run.bytes().all(|b| b.is_ascii_hexdigit())
            && run.bytes().any(|b| b.is_ascii_digit())
        {
            // How a report is called: the end of its id.
            Some("<reference>".into())
        } else if digits && run.len() == 13 {
            Some("<time>".into())
        } else if run.starts_with("fdm_") || run.starts_with("fdc_") || run.len() >= 43 {
            Some("<secret>".into())
        } else {
            None
        }
    });
    let mut text = text;
    // Of a claim. Then of the limits, in MCP and on the command line: what is left grows by the second.
    // That it is nobody else's count is in tests/usage.rs, with no clock in it.
    for unit in [
        " min left",
        " calls (and ",
        " changes (and ",
        " left now, and ",
    ] {
        let mut parts: Vec<&str> = text.split(unit).collect();
        let last = parts.pop().unwrap();
        let before = parts
            .iter()
            .map(|part| part.trim_end_matches(char::is_numeric));
        text = before
            .map(|part| format!("{part}<n>{unit}"))
            .collect::<String>()
            + last;
    }
    // And in the API.
    let mut parts = text.split("\"left\":");
    let first = parts.next().unwrap().to_owned();
    let text = parts.fold(first, |whole, part| {
        whole + "\"left\":<n>" + part.trim_start_matches(char::is_numeric)
    });
    // `2026-12-22T14:03:00Z`, and what a `<time>` says of it.
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find("T") {
        let (head, tail) = rest.split_at(at);
        let date = head.len() >= 10 && {
            let date = &head.as_bytes()[head.len() - 10..];
            date[4] == b'-' && date[7] == b'-' && date[..4].iter().all(u8::is_ascii_digit)
        };
        if date {
            out.push_str(&head[..head.len() - 10]);
            out.push_str("<time>");
            let end = tail[1..].find(|c: char| !(c.is_ascii_digit() || ":.Z+".contains(c)));
            rest = &tail[end.map_or(tail.len(), |end| end + 1)..];
        } else {
            out.push_str(&rest[..at + 1]);
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    let mut parts = out.split("<time ");
    let mut whole = parts.next().unwrap().to_owned();
    for part in parts {
        whole.push_str("<time/>");
        whole.push_str(part.split_once("</time>").map_or(part, |(_, after)| after));
    }
    whole
}

/// Whether two answers say the same, whatever the ids are.
pub fn same(a: &Answer, b: &Answer) -> bool {
    let settle = |text: &str| settled(text, &HashSet::new());
    a.status == b.status
        && settle(&a.headers) == settle(&b.headers)
        && settle(&a.body) == settle(&b.body)
}

/// The first thing of a side in a text that the caller did not write in the request.
pub fn leaks(side: &Side, caller: &Caller, sent: &Values, text: &str) -> Option<String> {
    let mut text = opened(text).to_lowercase();
    let around = |text: &str, at: usize| {
        let start = text[..at]
            .char_indices()
            .rev()
            .nth(60)
            .map_or(0, |(at, _)| at);
        text[start..].chars().take(160).collect::<String>()
    };
    let secret = format!("{}{SECRET}", side.word);
    if let Some(at) = text.find(&secret) {
        return Some(around(&text, at));
    }
    // What was sent may come back.
    let mut said: Vec<String> = Vec::new();
    for value in sent.values() {
        map_runs(&opened(&value.to_string()), |run| {
            said.push(run.to_lowercase());
            None
        });
    }
    said.retain(|run| run.len() > 3);
    said.extend(caller.may_see.iter().cloned());
    said.sort_by_key(|run| std::cmp::Reverse(run.len()));
    for run in said {
        text = text.replace(&run, "");
    }
    let marks = side.marks.iter().map(|mark| mark.to_lowercase());
    let found = marks
        .chain([side.word.to_owned()])
        .find_map(|word| text.find(&word));
    found.map(|at| around(&text, at))
}

/// What went wrong, all of it: one missing condition shows in many places.
#[derive(Default)]
pub struct Report {
    found: Mutex<Vec<String>>,
    reordered: AtomicBool,
    /// By operation without its action, and parameter: what it said when it did not work, or None
    /// once it has.
    tried: Mutex<BTreeMap<(String, String), Option<String>>>,
}

impl Report {
    fn add(&self, op: &Operation, caller: &Caller, values: &Values, what: &str) {
        let values = json!(values).to_string();
        let name = &caller.name;
        let text = format!("{} as {name} with {values}\n    {what}", op.name);
        self.found.lock().unwrap().push(text);
    }

    /// Whether one of this side's own values worked, for a parameter or, if it is "", at all.
    fn tried(&self, op: &str, param: &str, refused: Option<String>) {
        let mut tried = self.tried.lock().unwrap();
        let before = tried.entry((op.into(), param.into()));
        let before = before.or_insert_with(|| refused.clone());
        if refused.is_none() {
            *before = None;
        }
    }

    #[track_caller]
    pub fn finish(self) {
        let mut found = self.found.into_inner().unwrap();
        for ((op, param), refused) in self.tried.into_inner().unwrap() {
            if let Some(refused) = refused {
                found.push(format!(
                    "{op}: `{param}` never works, so nothing is proved by its being refused: see `means` and `NEEDS` in tests/isolation/meaning.rs\n    {refused}"
                ));
            }
        }
        found.sort();
        let shown = found
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        assert!(found.is_empty(), "{} found, such as:\n{shown}", found.len());
    }

    /// `finish`, for the test that has a search among its operations.
    #[track_caller]
    pub fn finish_with_searches(self) {
        let reordered = self.reordered.load(Ordering::Relaxed);
        self.finish();
        assert!(
            reordered,
            "searches come in the same order now: take SEARCHES out of tests/isolation/oracle.rs"
        );
    }

    /// `a` was asked about the other side and `b` about nothing.
    pub fn compare(
        &self,
        template: &Template,
        caller: &Caller,
        op: &Operation,
        sent: &Values,
        (a, b): (&Answer, &Answer),
    ) {
        if let Some(what) = differ(template, &template.other, a, b) {
            self.add(op, caller, sent, &what);
        }
        for text in [&a.headers, &a.body] {
            if let Some(leak) = leaks(&template.other, caller, sent, text) {
                self.add(op, caller, sent, &format!("shows the other side: {leak}"));
            }
        }
    }
}

/// How an answer about `side` differs from the one about nothing.
fn differ(template: &Template, side: &Side, a: &Answer, b: &Answer) -> Option<String> {
    if a.status != b.status || a.ok != b.ok {
        return Some(format!(
            "answers {} {}\n    and not {} {}",
            a.status,
            a.body.chars().take(300).collect::<String>(),
            b.status,
            b.body.chars().take(300).collect::<String>()
        ));
    }
    let settle = |text: &str| settled(&side.twin(&opened(text)), &template.known);
    for (a, b) in [(&a.headers, &b.headers), (&a.body, &b.body)] {
        let (a, b) = (settle(a), settle(b));
        if a != b {
            let same = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count();
            let from = |text: &str| {
                let start = same.saturating_sub(60);
                String::from_utf8_lossy(&text.as_bytes()[start..text.len().min(same + 160)])
                    .into_owned()
            };
            return Some(format!(
                "answers …{}…\n    and not …{}…",
                from(&a),
                from(&b)
            ));
        }
    }
    None
}

/// A value with the names of a side turned into names of nothing, those in cursors too. None if it
/// has none, as a number, which is something on every side.
fn twin(side: &Side, value: &Value) -> Option<Value> {
    let turned = match value {
        Value::String(text) => match decoded(text).filter(|inside| !inside.is_number()) {
            Some(inside) => {
                let inside = twin(side, &inside)?;
                json!(URL_SAFE_NO_PAD.encode(inside.to_string()))
            }
            None => json!(side.twin(text)),
        },
        Value::Array(list) => {
            let turned = list
                .iter()
                .map(|one| twin(side, one).unwrap_or_else(|| one.clone()));
            Value::Array(turned.collect())
        }
        Value::Object(object) => {
            let turned = object
                .iter()
                .map(|(name, one)| (name.clone(), twin(side, one).unwrap_or_else(|| one.clone())));
            Value::Object(turned.collect())
        }
        _ => return None,
    };
    (turned != *value).then_some(turned)
}

/// A row without the number that SQLite gave it.
fn row_without_number(row: &str) -> String {
    let (table, values) = row.split_once(": | ").unwrap();
    let (first, rest) = values.split_once(" | ").unwrap_or((values, ""));
    match first.parse::<i64>() {
        Ok(_) => format!("{table}: {rest}"),
        Err(_) => row.to_owned(),
    }
}

/// Runs a check for each operation, on as many threads as there are cores.
pub fn each(ops: &[Operation], check: impl AsyncFn(&Operation) + Sync) {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map_or(4, usize::from)
        .min(8);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                while let Some(op) = ops.get(next.fetch_add(1, Ordering::Relaxed)) {
                    runtime.block_on(check(op));
                }
            });
        }
    });
}

/// One operation, and a copy of both sides to try it on.
pub struct Bench<'a> {
    template: &'a Template,
    op: &'a Operation,
    report: &'a Report,
    copy: Copy,
    busy: Option<Copy>,
    /// The rows that the last request wrote.
    came: Rows,
    /// What the last two searches found, in order.
    searches: Mutex<Vec<Vec<String>>>,
}

impl<'a> Bench<'a> {
    pub fn new(template: &'a Template, op: &'a Operation, report: &'a Report) -> Self {
        Self {
            template,
            op,
            report,
            copy: template.copy(),
            busy: None,
            came: Rows::default(),
            searches: Mutex::default(),
        }
    }

    fn own(&self) -> Meaning<'a> {
        Meaning {
            op: self.op,
            side: &self.template.own,
        }
    }

    fn params(&self) -> impl Iterator<Item = &'a Param> + use<'a> {
        let op = self.op;
        op.params.iter().filter(move |param| {
            let elsewhere = (op.name.as_str(), param.name.as_str());
            !(op.surface == Surface::Command && ELSEWHERE.contains(&elsewhere))
        })
    }

    /// Asks, and sees that no row of the other side changed and nothing of it came into this one's.
    async fn ask(&mut self, caller: &Caller, values: &Values) -> Answer {
        let mut answer = call(&self.copy, caller, self.op, values).await;
        if answer.status == 429 {
            // Of all the attempts so far, which a new copy has not seen.
            self.copy = self.template.copy();
            answer = call(&self.copy, caller, self.op, values).await;
        }
        self.came = Rows::default();
        let Some((went, came)) = self.copy.changes() else {
            return answer;
        };
        if went.0.is_empty() && came.0.is_empty() {
            return answer;
        }
        self.copy = self.template.copy();
        let say = |what: String| self.report.add(self.op, caller, values, &what);
        // A command may be several requests, with one that is refused after others.
        if !answer.ok && self.op.surface != Surface::Command {
            say(format!(
                "is refused, and still changes {:?} {:?}",
                went.0, came.0
            ));
        }
        if self.op.reads() {
            say(format!("reads, and changes {:?} {:?}", went.0, came.0));
        }
        let nothing = Values::new();
        for (rows, sent) in [(&went, &nothing), (&came, values)] {
            for (file, row) in &rows.0 {
                let apart = self.template.apart.contains(file);
                if apart || self.touches(caller, values, sent, row) {
                    say(format!("changes the other side: {file} {row}"));
                }
            }
        }
        self.came = came;
        answer
    }

    fn touches(&self, caller: &Caller, values: &Values, sent: &Values, row: &str) -> bool {
        let other = &self.template.other;
        let mut sent = sent.clone();
        if self.adds_an_account(caller, values) {
            for key in ["user", "user_id", "user_name"] {
                sent.insert(key.into(), json!(other.id(key)));
            }
        }
        leaks(other, caller, &sent, row).is_some()
    }

    /// Whether this is the exception, from somebody who may.
    fn adds_an_account(&self, caller: &Caller, values: &Values) -> bool {
        let (op, param) = ADDS_AN_ACCOUNT;
        let (own, other) = (&self.template.own, &self.template.other);
        self.op.name == op
            && caller.name == own.agents["admin"].name
            && values["ws"] == json!(own.word)
            && values[param] == json!(other.id("user"))
    }

    fn leak(&self, side: &Side, caller: &Caller, values: &Values, answer: &Answer) {
        for text in [&answer.headers, &answer.body] {
            if let Some(leak) = leaks(side, caller, values, text) {
                let what = format!("shows the other side: {leak}");
                self.report.add(self.op, caller, values, &what);
            }
        }
    }

    /// Everything works with a side's own values, or its being refused with others says nothing. Then
    /// it says nothing of the opposite side, and for `own` it is the same whatever happens there.
    pub async fn works_for(&mut self, side: &Side, caller: &Caller) {
        let own = Meaning { op: self.op, side };
        let must = side.word == self.template.own.word;
        if self.op.params.is_empty() {
            let request = own.request(None);
            let answer = self.works(side, caller, &request).await;
            if must {
                self.tried(&self.op.name, "", &request, &answer);
            }
        }
        for param in self.params() {
            let needed = own.request(Some(param)).remove(&param.name);
            for value in needed.into_iter().chain(own.own(&param.name, &param.shape)) {
                let mut request = own.request(Some(param));
                request.insert(param.name.clone(), value);
                let answer = self.works(side, caller, &request).await;
                if must {
                    self.tried(&self.op.name, "", &request, &answer);
                    // Not every action takes every parameter.
                    self.tried(&self.op.base, &param.name, &request, &answer);
                }
                let one = matches!(param.shape, Shape::Text | Shape::Number);
                if answer.ok && !self.op.reads() && one {
                    // The others are other names of the same. A flag or a choice does something else.
                    break;
                }
            }
        }
    }

    fn tried(&self, op: &str, param: &str, request: &Values, answer: &Answer) {
        let refused = || {
            format!(
                "{} answers {} {}",
                json!(request),
                answer.status,
                answer.body
            )
        };
        self.report.tried(op, param, (!answer.ok).then(refused));
    }

    /// The answer; of a search, those of all its pages, with the results sorted.
    async fn answer(&self, copy: &Copy, caller: &Caller, request: &Values, search: bool) -> Answer {
        if !search {
            return call(copy, caller, self.op, request).await;
        }
        let mut request = request.clone();
        request.remove("cursor");
        request.entry("limit".into()).or_insert(json!(5));
        let mut parts: Vec<String> = Vec::new();
        loop {
            let mut answer = call(copy, caller, self.op, &request).await;
            let next = next_cursor(&answer.body);
            // Each result is one part, whatever is between them another.
            let body = answer
                .body
                .replace("{\"kind\"", "\n{\"kind\"")
                .replace("}]", "},\n]");
            let body = body
                .replace("<li class=\"result\"", "\n<li")
                .replace("</ol>", "\n</ol>");
            parts.extend(body.replace("\n  ", " ").lines().map(str::to_owned));
            let Some(next) = next else {
                let known = &self.template.known;
                let as_found = parts.iter().map(|part| settled(part, known)).collect();
                self.searches.lock().unwrap().push(as_found);
                parts.sort();
                answer.body = parts.join("\n");
                return answer;
            };
            assert!(parts.len() < 10_000, "{}: no last page", self.op.name);
            request.insert("cursor".into(), json!(next));
        }
    }

    async fn works(&mut self, side: &Side, caller: &Caller, request: &Values) -> Answer {
        let template = self.template;
        if side.word == template.other.word {
            let answer = call(&self.copy, caller, self.op, request).await;
            if self.copy.changes().is_some() {
                self.copy = template.copy();
            }
            self.leak(&template.own, caller, request, &answer);
            return answer;
        }
        let answer = self.ask(caller, request).await;
        self.leak(&template.other, caller, request, &answer);
        // A command asks the API, which is asked itself.
        if self.op.surface == Surface::Command {
            return answer;
        }
        let search = SEARCHES.contains(&self.op.name.as_str());
        let mut a = answer.clone();
        let mut found = None;
        // Twice, as in `probe`.
        for again in [false, true] {
            if again {
                a = self.ask(caller, request).await;
            }
            if search {
                a = self.answer(&self.copy, caller, request, search).await;
            }
            let mut busy = self.busy.take().unwrap_or_else(|| template.busy_copy());
            let b = self.answer(&busy, caller, request, search).await;
            found = differ(template, &template.other, &a, &b);
            let searches = std::mem::take(&mut *self.searches.lock().unwrap());
            if let [a, b] = &searches[..]
                && a != b
            {
                self.report.reordered.store(true, Ordering::Relaxed);
            }
            let changes = busy.changes();
            if changes.is_none() {
                self.busy = Some(busy);
            }
            let came = |rows: &Rows| -> Vec<String> {
                let row = |(_, row): &(String, String)| {
                    settled(&row_without_number(row), &template.known)
                };
                let mut came: Vec<String> = rows.0.iter().map(row).collect();
                came.sort();
                came
            };
            let changes = changes.map_or(Rows::default(), |(_, came)| came);
            let (a, b) = (came(&self.came), came(&changes));
            if found.is_none() && a != b {
                found = Some(format!("writes {a:?}\n    and with more there {b:?}"));
            }
            if found.is_none() {
                return answer;
            }
        }
        let what = format!(
            "depends on how much there is on the other side: {}",
            found.unwrap()
        );
        self.report.add(self.op, caller, request, &what);
        answer
    }

    /// Each parameter with each thing of the other side, among this side's own; then all at once.
    pub async fn sees_nothing_as(&mut self, caller: &Caller) {
        let own = self.own();
        let theirs = Meaning {
            op: self.op,
            side: &self.template.other,
        };
        let request = own.request(None);
        let answer = self.ask(caller, &request).await;
        self.leak(&self.template.other, caller, &request, &answer);

        let mut all = own.request(None);
        for param in self.params() {
            // Somebody on both sides may look at the other: what they may not is mix them.
            if param.name == "ws" && !caller.may_see.is_empty() {
                continue;
            }
            for (n, value) in theirs
                .foreign(&param.name, &param.shape)
                .into_iter()
                .enumerate()
            {
                let mut request = own.request(Some(param));
                if let (Value::Array(theirs), Some(Value::Array(_))) =
                    (&value, request.get(&param.name))
                {
                    let mut mixed = own.own(&param.name, &param.shape).swap_remove(0);
                    mixed.as_array_mut().unwrap().extend(theirs.clone());
                    request.insert(param.name.clone(), mixed);
                    self.probe(caller, &self.template.other, &request).await;
                }
                request.insert(param.name.clone(), value.clone());
                self.probe(caller, &self.template.other, &request).await;
                if n == 0 && param.required {
                    all.insert(param.name.clone(), value);
                }
            }
        }
        if self.op.takes("ws") {
            // Everything of the other side: under this one's name, then under its own.
            if caller.may_see.is_empty() {
                self.probe(caller, &self.template.other, &all).await;
            }
            all.insert("ws".into(), json!(self.template.own.word));
        }
        self.probe(caller, &self.template.other, &all).await;
    }

    /// Asks about something of a side, then about the same of nothing.
    async fn probe(&mut self, caller: &Caller, side: &Side, request: &Values) {
        let mut found = None;
        // Twice, for the time may have gone from one minute to the next in between.
        for _ in 0..2 {
            let a = self.ask(caller, request).await;
            if self.adds_an_account(caller, request) {
                return self.added(caller, request, &a).await;
            }
            self.leak(side, caller, request, &a);
            let object = Value::Object(request.clone().into_iter().collect());
            let Some(Value::Object(nothing)) = twin(side, &object) else {
                return;
            };
            let nothing: Values = nothing.into_iter().collect();
            let b = self.ask(caller, &nothing).await;
            found = differ(self.template, side, &a, &b);
            if found.is_none() {
                return;
            }
        }
        self.report.add(self.op, caller, request, &found.unwrap());
    }

    /// `ADDS_AN_ACCOUNT`: it answers with the documented fields and nothing more.
    async fn added(&mut self, caller: &Caller, request: &Values, answer: &Answer) {
        let other = &self.template.other;
        let say = |what: &str| self.report.add(self.op, caller, request, what);
        if !answer.ok {
            return say(
                "no longer adds an account by name: take ADDS_AN_ACCOUNT out of tests/isolation/oracle.rs",
            );
        }
        let member: Value = serde_json::from_str(&answer.body).unwrap();
        let mut rest = member.as_object().unwrap().clone();
        for (field, value) in [
            ("username", json!(other.id("user"))),
            ("user_id", json!(other.id("user_id"))),
            ("display_name", json!(other.id("user_name"))),
            ("role", request["role"].clone()),
        ] {
            if rest.remove(field) != Some(value) {
                say(&format!("answers another {field}: {member}"));
            }
        }
        if !rest.remove("created_at").is_some_and(|at| at.is_string()) || !rest.is_empty() {
            say(&format!("answers more than docs/api.md says: {member}"));
        }
    }

    /// Whoever has no business on this side, with everything right but that: a credential that is no
    /// longer good is one that never was, and to anybody else this side does not exist.
    pub async fn refuses_like_a_stranger(&mut self) {
        let own = &self.template.own;
        let request = self.own().request(None);
        let sessions = !self.op.is_api() && self.op.surface != Surface::Tool;
        let of_this_surface =
            |caller: &&Caller| matches!(caller.credential, Credential::Session(_)) == sessions;
        let stranger = match sessions {
            true => Caller::session("nobody", &"x".repeat(43)),
            false => Caller::token("nobody", &format!("fdm_{}", "x".repeat(43))),
        };
        for caller in self.template.suspended.iter().filter(of_this_surface) {
            let answer = self.ask(caller, &request).await;
            if !self.op.takes("ws") && sessions {
                // What is everybody's, such as the login.
                continue;
            }
            if self.own().takes_a_key() {
                continue;
            }
            self.leak(own, caller, &request, &answer);
            if answer.ok && self.op.surface != Surface::Command {
                self.report
                    .add(self.op, caller, &request, "answers who is suspended");
            }
        }
        for caller in self.template.dead.iter().filter(of_this_surface) {
            let a = self.ask(caller, &request).await;
            let b = self.ask(&stranger, &request).await;
            if !self.own().takes_a_key() {
                self.leak(own, caller, &request, &a);
            }
            if let Some(what) = differ(self.template, own, &a, &b) {
                self.report.add(self.op, caller, &request, &what);
            }
        }
        if !self.op.takes("ws") {
            return;
        }
        let agents = self.template.other.agents.values();
        let outside = self
            .template
            .outside
            .iter()
            .chain(agents)
            .filter(of_this_surface);
        for caller in outside.cloned().collect::<Vec<_>>() {
            self.probe(&caller, own, &request).await;
        }
    }
    /// A page for whoever runs the server, which works for them.
    pub async fn works_for_superadmin(&mut self) {
        let caller = self.template.superadmin.clone();
        let own = self.own();
        for param in std::iter::once(None).chain(self.params().map(Some)) {
            let values = param.map_or(Vec::new(), |param| own.own(&param.name, &param.shape));
            let requests = match param {
                None => vec![own.request(None)],
                Some(param) => values
                    .into_iter()
                    .map(|value| {
                        let mut request = own.request(Some(param));
                        request.insert(param.name.clone(), value);
                        request
                    })
                    .collect(),
            };
            for request in requests {
                let answer = call(&self.copy, &caller, self.op, &request).await;
                self.copy = self.template.copy();
                let name = param.map_or("", |param| &param.name);
                self.tried(&self.op.base, name, &request, &answer);
            }
        }
    }

    /// To anybody else it is a page that does not exist.
    pub async fn is_hidden_from(&mut self, caller: &Caller) {
        let Surface::Http { method, .. } = &self.op.surface else {
            panic!("{} is no page", self.op.name)
        };
        let nowhere = Operation {
            surface: Surface::Http {
                method: method.clone(),
                path: "/nowhere".into(),
            },
            ..self.op.clone()
        };
        for side in [&self.template.own, &self.template.other] {
            let request = Meaning { op: self.op, side }.request(None);
            let answer = self.ask(caller, &request).await;
            let nothing = call(&self.copy, caller, &nowhere, &request).await;
            if let Some(what) = differ(self.template, side, &answer, &nothing) {
                self.report.add(self.op, caller, &request, &what);
            }
        }
    }
}
