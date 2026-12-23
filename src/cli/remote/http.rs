//! The one HTTP client: a server's JSON API, and its stream of events.

use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};
use ureq::config::ConfigBuilder;
use ureq::http::{HeaderValue, Method, Request, Response, Uri, header};
use ureq::middleware::MiddlewareNext;
use ureq::tls::TlsConfig;
use ureq::typestate::AgentScope;
use ureq::{Agent, Body, SendBody};

use super::failure::{Failure, OTHER, Result, USAGE};
use super::output::Output;
use crate::http::is_loopback;
use crate::operation::{AGAIN_HEADER, COMMAND_HEADER};

const CONNECT: Duration = Duration::from_secs(10);
/// For a whole call: nothing the API does takes long.
const CALL: Duration = Duration::from_secs(30);
/// The stream says something every 15 seconds. This long without a word, it is dead.
const SILENCE: Duration = Duration::from_secs(40);
/// For a whole file, which a slow connection takes long to send.
const FILE: Duration = Duration::from_secs(10 * 60);
const MAX_ANSWER: u64 = 64 * 1024 * 1024;

/// What every HTTP client here starts from: TLS, and answers of failure that can be read.
pub fn agent() -> ConfigBuilder<AgentScope> {
    // Deprecated for having no post-quantum key exchange. aws-lc has it, but is a heavier build,
    // and what is protected here is a token that can be revoked.
    #[allow(deprecated)]
    let crypto = Arc::new(rustls::crypto::ring::default_provider());
    let tls = TlsConfig::builder().unversioned_rustls_crypto_provider(crypto);
    Agent::config_builder()
        .tls_config(tls.build())
        .http_status_as_error(false)
}

/// An address that may be sent a token.
#[derive(Clone)]
pub struct Server {
    base: String,
    loopback: bool,
    encrypted: bool,
}

impl Server {
    pub fn parse(url: &str, allow_http: bool) -> Result<Self> {
        let bad = |why: &str| Failure::usage(format!("the server's URL {why}"));
        let base = url.trim_end_matches('/');
        let uri: Uri = base.parse().map_err(|_| bad("is not a URL"))?;
        let (Some(scheme), Some(authority)) = (uri.scheme_str(), uri.authority()) else {
            return Err(bad("must start with https:// or http://"));
        };
        if authority.as_str().contains('@') || uri.query().is_some() {
            return Err(bad(
                "must be only an address, like https://feedme.example.com",
            ));
        }
        let host = authority.host().trim_matches(['[', ']']);
        let loopback = is_loopback(host);
        match scheme {
            "https" => {}
            "http" if loopback || allow_http => {}
            "http" => {
                return Err(Failure::new(
                    USAGE,
                    "insecure_url",
                    format!(
                        "{base} is plain http, where anyone on the way can read the token: use \
                         https, or --allow-http if the network is trusted"
                    ),
                ));
            }
            _ => return Err(bad("must start with https:// or http://")),
        }
        Ok(Self {
            base: base.to_owned(),
            loopback,
            encrypted: scheme == "https",
        })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// The token that a one-time code is worth.
    pub fn exchange(&self, code: &str) -> Result<String> {
        let request = Request::post(format!("{}/api/v1/codes/exchange", self.base))
            .header(header::CONTENT_TYPE, "application/json")
            .body(json!({ "code": code }).to_string())
            .map_err(|error| Failure::usage(format!("cannot ask that of the server: {error}")))?;
        let answer = self.agent(CALL).run(request);
        let token = read(
            &self.base,
            answer.map_err(|error| unreachable(&self.base, &error))?,
        )?;
        match token["secret"].as_str() {
            Some(secret) => Ok(secret.to_owned()),
            None => Err(Failure::from_api(201, None)),
        }
    }

    /// The one set-up of the HTTP client, whose calls take at most `timeout`.
    pub fn agent(&self, timeout: Duration) -> Agent {
        let mut config = agent()
            .user_agent(concat!("feedme-cli/", env!("CARGO_PKG_VERSION")))
            .middleware(say_the_command)
            // The token goes to the server it is for, and nowhere that one points to.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_connect(Some(CONNECT))
            .timeout_global(Some(timeout));
        if self.loopback {
            // A proxy would get the plain request, token included.
            config = config.proxy(None);
        }
        config.build().new_agent()
    }
}

static COMMAND: OnceLock<String> = OnceLock::new();
static ASKED: AtomicBool = AtomicBool::new(false);

/// Says which command the requests of this process are for, by its name alone.
pub fn asks_for(command: String) {
    let _ = COMMAND.set(command);
}

fn say_the_command(
    mut request: Request<SendBody>,
    next: MiddlewareNext,
) -> std::result::Result<Response<Body>, ureq::Error> {
    if let Some(command) = COMMAND.get().and_then(|name| name.parse().ok()) {
        let headers = request.headers_mut();
        headers.insert(COMMAND_HEADER, command);
        if ASKED.swap(true, Ordering::Relaxed) {
            headers.insert(AGAIN_HEADER, HeaderValue::from_static("1"));
        }
    }
    next.handle(request)
}

/// The header that says who is asking.
pub fn authorization(token: &str) -> Result<String> {
    let token = token.trim();
    if !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(Failure::usage("the token has characters that no token has"));
    }
    Ok(format!("Bearer {token}"))
}

pub struct Client {
    agent: Agent,
    base: String,
    authorization: String,
    exposed: bool,
    workspace: OnceLock<String>,
}

pub type Query<'a> = [(&'a str, String)];

impl Client {
    pub fn new(server: Server, token: &str) -> Result<Self> {
        let authorization = authorization(token)?;
        Ok(Self {
            agent: server.agent(CALL),
            exposed: !server.loopback && !server.encrypted,
            base: server.base,
            authorization,
            workspace: OnceLock::new(),
        })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// Whether it took `--allow-http` to get here.
    pub fn is_exposed(&self) -> bool {
        self.exposed
    }

    fn url(&self, path: &[&str], query: &Query) -> String {
        let mut url = format!("{}/api/v1", self.base);
        for segment in path {
            url.push('/');
            encode(segment, &mut url);
        }
        for (index, (name, value)) in query.iter().enumerate() {
            url.push(if index == 0 { '?' } else { '&' });
            url.push_str(name);
            url.push('=');
            encode(value, &mut url);
        }
        url
    }

    fn unreachable(&self, error: &ureq::Error) -> Failure {
        unreachable(&self.base, error)
    }

    pub fn call(
        &self,
        method: Method,
        path: &[&str],
        query: &Query,
        body: Option<&Value>,
    ) -> Result<Value> {
        let request = Request::builder()
            .method(method)
            .uri(self.url(path, query))
            .header(header::AUTHORIZATION, &self.authorization);
        let invalid = |error| Failure::usage(format!("cannot ask that of the server: {error}"));
        let answer = match body {
            None => self.agent.run(request.body(()).map_err(invalid)?),
            Some(body) => {
                let request = request.header(header::CONTENT_TYPE, "application/json");
                self.agent
                    .run(request.body(body.to_string()).map_err(invalid)?)
            }
        };
        read(
            &self.base,
            answer.map_err(|error| self.unreachable(&error))?,
        )
    }

    pub fn get(&self, path: &[&str], query: &Query) -> Result<Value> {
        self.call(Method::GET, path, query, None)
    }

    /// The slug of the token's workspace, asked for once.
    fn workspace(&self) -> Result<&str> {
        if let Some(slug) = self.workspace.get() {
            return Ok(slug);
        }
        let me = self.get(&["me"], &[])?;
        let slug = me["workspace"].as_str().unwrap_or_default().to_owned();
        Ok(self.workspace.get_or_init(|| slug))
    }

    /// A call to a path under the workspace.
    pub fn ask(
        &self,
        method: Method,
        path: &[&str],
        query: &Query,
        body: Option<&Value>,
    ) -> Result<Value> {
        let path = [&["workspaces", self.workspace()?], path].concat();
        self.call(method, &path, query, body)
    }

    pub fn fetch(&self, path: &[&str]) -> Result<Value> {
        self.ask(Method::GET, path, &[], None)
    }

    pub fn send(&self, method: Method, path: &[&str], body: Value) -> Result<Value> {
        self.ask(method, path, &[], Some(&body))
    }

    /// A list: the page asked for, or all of them as one.
    pub fn list(&self, path: &[&str], query: &Query, paging: &Paging) -> Result<Value> {
        let mut query = query.to_vec();
        query.extend(paging.limit.map(|limit| ("limit", limit.to_string())));
        if paging.all {
            query.push(("limit", "100".into()));
        }
        let mut cursor = paging.cursor.clone();
        let mut items = Vec::new();
        loop {
            let mut query = query.clone();
            query.extend(cursor.map(|cursor| ("cursor", cursor)));
            let mut page = self.ask(Method::GET, path, &query, None)?;
            if !paging.all {
                return Ok(page);
            }
            if let Value::Array(more) = page["items"].take() {
                items.extend(more);
            }
            cursor = page["next_cursor"].as_str().map(str::to_owned);
            if cursor.is_none() {
                return Ok(json!({ "items": items, "next_cursor": null }));
            }
        }
    }

    /// Sends `size` bytes as they are.
    pub fn upload(
        &self,
        path: &[&str],
        query: &Query,
        content: impl Read,
        size: u64,
    ) -> Result<Value> {
        let path = [&["workspaces", self.workspace()?], path].concat();
        let mut content = content;
        let request = Request::builder()
            .method(Method::POST)
            .uri(self.url(&path, query))
            .header(header::AUTHORIZATION, &self.authorization)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, size)
            // So that a refusal comes before the file is sent, and is read.
            .header(header::EXPECT, "100-continue")
            .body(SendBody::from_reader(&mut content))
            .map_err(|error| Failure::usage(error.to_string()))?;
        let request = self.agent.configure_request(request);
        let request = request.timeout_global(Some(FILE)).build();
        let answer = self.agent.run(request);
        read(
            &self.base,
            answer.map_err(|error| self.unreachable(&error))?,
        )
    }

    /// The bytes at a path under the workspace.
    pub fn download(&self, path: &[&str]) -> Result<impl Read + use<>> {
        let path = [&["workspaces", self.workspace()?], path].concat();
        let request = Request::builder()
            .uri(self.url(&path, &[]))
            .header(header::AUTHORIZATION, &self.authorization)
            .body(())
            .map_err(|error| Failure::usage(error.to_string()))?;
        let request = self.agent.configure_request(request);
        let request = request.timeout_global(Some(FILE)).build();
        let answer = self.agent.run(request);
        let answer = answer.map_err(|error| self.unreachable(&error))?;
        if answer.status() != 200 {
            return Err(match read(&self.base, answer) {
                Ok(_) => Failure::from_api(200, None),
                Err(failure) => failure,
            });
        }
        Ok(answer.into_body().into_reader())
    }

    /// The id of the latest event, 0 if there is none.
    pub fn latest_event(&self) -> Result<i64> {
        let page = self.ask(Method::GET, &["events"], &[("limit", "1".into())], None)?;
        Ok(page["items"][0]["id"].as_i64().unwrap_or(0))
    }

    fn stream(&self, after: i64) -> Result<BufReader<ureq::BodyReader<'static>>> {
        let path = ["workspaces", self.workspace()?, "events", "stream"];
        let request = Request::builder()
            .uri(self.url(&path, &[]))
            .header(header::AUTHORIZATION, &self.authorization)
            .header("last-event-id", after)
            .body(())
            .map_err(|error| Failure::usage(error.to_string()))?;
        let request = self.agent.configure_request(request);
        let request = request
            .timeout_global(None)
            .timeout_recv_response(Some(CALL))
            .timeout_per_read(Some(SILENCE))
            .build();
        let answer = self.agent.run(request);
        let answer = answer.map_err(|error| self.unreachable(&error))?;
        let kind = answer.headers().get(header::CONTENT_TYPE);
        if answer.status() != 200 || kind.is_none_or(|kind| kind != "text/event-stream") {
            return Err(match read(&self.base, answer) {
                Ok(_) => Failure::from_api(200, None),
                Err(failure) => failure,
            });
        }
        Ok(BufReader::new(answer.into_body().into_reader()))
    }
}

fn unreachable(base: &str, error: &ureq::Error) -> Failure {
    Failure::network(format!("cannot reach {base}: {error}"))
}

fn read(base: &str, answer: Response<Body>) -> Result<Value> {
    let status = answer.status();
    if status.is_redirection() {
        let to = answer.headers().get(header::LOCATION);
        return Err(Failure::new(
            OTHER,
            "redirected",
            format!(
                "the server redirects to {}: use its real address as the URL",
                to.and_then(|to| to.to_str().ok()).unwrap_or("another one")
            ),
        ));
    }
    let text = answer
        .into_body()
        .into_with_config()
        .limit(MAX_ANSWER)
        .read_to_string()
        .map_err(|error| unreachable(base, &error))?;
    let value = serde_json::from_str::<Value>(&text).ok();
    if status.is_success() {
        return match value {
            Some(value) => Ok(value),
            None if text.is_empty() => Ok(json!({ "ok": true })),
            None => Err(Failure::from_api(status.as_u16(), None)),
        };
    }
    let error = value.and_then(|mut value| value.get_mut("error").map(Value::take));
    let error = error.filter(|error| error["code"].is_string());
    Err(Failure::from_api(status.as_u16(), error))
}

/// Everything but what RFC 3986 leaves unreserved.
fn encode(text: &str, into: &mut String) {
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            into.push(byte.into());
        } else {
            into.push_str(&format!("%{byte:02X}"));
        }
    }
}

#[derive(clap::Args, Default)]
pub struct Paging {
    /// How many to list at most, up to 100 [default: 50]
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(1..=100))]
    pub limit: Option<u8>,
    /// Go on from here: the `next_cursor` of the list before
    #[arg(long)]
    pub cursor: Option<String>,
    /// List everything, however long
    #[arg(long, conflicts_with = "limit")]
    pub all: bool,
}

/// The workspace's events after one, for ever: when the connection drops it opens another, and
/// goes on from the last event it gave.
pub struct Follow<'c> {
    client: &'c Client,
    output: Output,
    last: i64,
    lines: Option<BufReader<ureq::BodyReader<'static>>>,
    /// Attempts that failed since something was last heard.
    failures: u32,
}

impl<'c> Follow<'c> {
    pub fn new(client: &'c Client, output: Output, after: i64) -> Self {
        Self {
            client,
            output,
            last: after,
            lines: None,
            failures: 0,
        }
    }

    /// Blocks until there is one. Fails only on what trying again would not change, like a token
    /// that was revoked.
    pub fn next(&mut self) -> Result<Value> {
        let mut line = Vec::new();
        loop {
            let Some(lines) = &mut self.lines else {
                match self.client.stream(self.last) {
                    Ok(lines) => self.lines = Some(lines),
                    Err(failure) if failure.exit == super::failure::NETWORK => {
                        self.pause(failure.message());
                    }
                    Err(failure) => return Err(failure),
                }
                continue;
            };
            line.clear();
            match lines.read_until(b'\n', &mut line) {
                Ok(length) if length > 0 && line.ends_with(b"\n") => {
                    self.failures = 0;
                    // The id is in the data too, and every event is one line of it.
                    let Some(data) = line.strip_prefix(b"data:") else {
                        continue;
                    };
                    let event: Value =
                        serde_json::from_slice(data).map_err(|_| Failure::from_api(200, None))?;
                    self.last = event["id"].as_i64().unwrap_or(self.last);
                    return Ok(event);
                }
                Ok(_) => self.pause("the stream ended"),
                Err(error) => self.pause(&error.to_string()),
            }
        }
    }

    fn pause(&mut self, why: &str) {
        self.lines = None;
        let wait = backoff(self.failures);
        if self.failures == 0 {
            let last = self.last;
            self.output
                .note(&format!("{why}; reconnecting, from event {last} on"));
        }
        self.failures += 1;
        std::thread::sleep(wait);
    }
}

/// 1, 2, 4… up to 30 seconds.
pub fn backoff(failures: u32) -> Duration {
    Duration::from_secs((1 << failures.min(5)).min(30))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_only_to_this_machine_unless_allowed() {
        let ok = |url, allow| Server::parse(url, allow).is_ok();
        for url in [
            "http://localhost:3000",
            "http://LOCALHOST",
            "http://127.0.0.1:3000/",
            "http://[::1]:3000",
            "https://feedme.example.com/base",
        ] {
            assert!(ok(url, false), "{url}");
        }
        for url in [
            "http://feedme.example.com",
            "http://localhost.example.com",
            "http://127.0.0.1.example.com",
            "http://10.0.0.1:3000",
        ] {
            assert!(!ok(url, false), "{url}");
            assert!(ok(url, true), "{url}");
        }
        for url in [
            "",
            "localhost:3000",
            "ftp://localhost",
            "http://localhost@example.com",
            "https://example.com?a=b",
        ] {
            assert!(!ok(url, true), "{url}");
        }
    }

    #[test]
    fn names_are_encoded_as_one_segment() {
        let mut url = String::new();
        encode("Em andamento/ç?", &mut url);
        assert_eq!(url, "Em%20andamento%2F%C3%A7%3F");
    }
}
