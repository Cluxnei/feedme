//! `feedme mcp`: an MCP server over stdio for the clients that cannot reach one over HTTP. It only
//! forwards: each line from stdin is posted to a feedme server's `/mcp`, and its answer is a line on
//! stdout. It knows no tool and keeps no state but the protocol version that a handshake settled.
//!
//! Nothing but protocol messages goes to stdout, and the token goes nowhere but to the server.

use std::io::{BufRead, Write};
use std::process::ExitCode;
use std::sync::{Mutex, PoisonError, RwLock};
use std::time::Duration;

use anyhow::{Context, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use super::remote::failure::Failure;
use super::remote::output::Output;
use super::remote::{Connection, config, http};

/// For a whole call.
const CALL: Duration = Duration::from_secs(60);

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    connection: Connection,
}

struct Bridge {
    agent: ureq::Agent,
    endpoint: String,
    authorization: String,
    /// What `initialize` answered, which clients of the older revisions do not repeat on each message
    /// here, and HTTP wants in a header.
    negotiated: RwLock<Option<String>>,
}

/// Ends with the exit codes of the other commands that talk to a server.
pub fn run(args: Args) -> ExitCode {
    match connect(&args.connection) {
        Ok(bridge) => match bridge.serve() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: {error:#}");
                ExitCode::FAILURE
            }
        },
        Err(failure) => {
            Output::new(false).failure(&failure);
            ExitCode::from(failure.exit)
        }
    }
}

/// Finds the server and the token as the other commands do, and with their rules on where a token
/// may go.
fn connect(connection: &Connection) -> Result<Bridge, Failure> {
    let (server, token) = config::server(connection)?;
    Ok(Bridge {
        agent: server.agent(CALL),
        endpoint: format!("{}/mcp", server.base().trim_end_matches("/mcp")),
        authorization: http::authorization(&token)?,
        negotiated: RwLock::new(None),
    })
}

impl Bridge {
    /// Until stdin ends.
    fn serve(&self) -> anyhow::Result<()> {
        let stdout = Mutex::new(std::io::stdout());
        // Leaving the scope waits for the answers still to come once stdin has ended.
        std::thread::scope(|scope| {
            for line in std::io::stdin().lock().lines() {
                let line = line.context("cannot read stdin")?;
                if line.trim().is_empty() {
                    continue;
                }
                let stdout = &stdout;
                // Each on its own, so that a slow call does not hold the others up.
                scope.spawn(move || {
                    if let Some(answer) = self.answer(&line) {
                        let mut stdout = stdout.lock().unwrap_or_else(PoisonError::into_inner);
                        // Fails when the client is gone, and then stdin ends too.
                        let _ = writeln!(stdout, "{answer}").and_then(|()| stdout.flush());
                    }
                });
            }
            Ok(())
        })
    }

    /// The line to answer with. None for a notification, which gets no answer.
    fn answer(&self, line: &str) -> Option<Value> {
        let message: Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(_) => return Some(error(&Value::Null, -32700, "not JSON")),
        };
        let answer = self.forward(line, &message);
        let id = message.get("id")?;
        Some(answer.unwrap_or_else(|problem| error(id, -32000, &format!("{problem:#}"))))
    }

    fn forward(&self, line: &str, message: &Value) -> anyhow::Result<Value> {
        let params = &message["params"];
        let method = message["method"].as_str().unwrap_or_default();
        let mut request = self
            .agent
            .post(&self.endpoint)
            .header("Authorization", &self.authorization)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("Mcp-Method", method);
        let negotiated = self
            .negotiated
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let own = params["_meta"]["io.modelcontextprotocol/protocolVersion"].as_str();
        if let Some(version) = own.map(str::to_owned).or(negotiated) {
            request = request.header("MCP-Protocol-Version", version);
        }
        if let Some(name) = params["name"].as_str().or(params["uri"].as_str()) {
            request = request.header("Mcp-Name", header_value(name));
        }

        let mut response = request
            .send(line)
            .with_context(|| format!("cannot reach {}", self.endpoint))?;
        let status = response.status().as_u16();
        let body = response.body_mut().read_to_string().unwrap_or_default();
        match serde_json::from_str::<Value>(&body) {
            // Errors of the protocol come with a status of their own.
            Ok(answer) if answer.get("jsonrpc").is_some() => {
                if method == "initialize"
                    && let Some(version) = answer["result"]["protocolVersion"].as_str()
                {
                    let mut negotiated = self
                        .negotiated
                        .write()
                        .unwrap_or_else(PoisonError::into_inner);
                    *negotiated = Some(version.to_owned());
                }
                Ok(answer)
            }
            answer if status == 401 => {
                // The server's words say whether it got a token at all.
                let said = answer
                    .ok()
                    .and_then(|answer| answer["error"]["message"].as_str().map(str::to_owned));
                let said = said.unwrap_or_else(|| "authentication required".into());
                bail!("feedme refused the token: {said}. Ask your user for another")
            }
            answer if status == 429 => {
                let said = answer
                    .ok()
                    .and_then(|answer| answer["error"]["message"].as_str().map(str::to_owned));
                bail!(
                    "{}",
                    said.unwrap_or_else(|| "too many requests: wait a minute".into())
                )
            }
            _ => bail!(
                "{} answered {status}, not as an MCP server: check the URL",
                self.endpoint
            ),
        }
    }
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// As the specification has it: in base64 when it could not be sent, or read back, as it is.
fn header_value(name: &str) -> String {
    let plain = name.bytes().all(|byte| matches!(byte, b' '..=b'~'))
        && name.trim() == name
        && !name.starts_with("=?base64?");
    if plain {
        name.to_owned()
    } else {
        format!("=?base64?{}?=", STANDARD.encode(name))
    }
}
