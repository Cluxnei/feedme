//! Agents and their tokens, for an agent that is an admin.

use serde_json::{Value, json};
use ureq::http::Method;

use super::failure::Result;
use super::http::{Client, Paging};
use super::output::{Output, text, when};
use super::show_list;

const ROLES: [&str; 3] = ["viewer", "member", "admin"];

#[derive(clap::Subcommand)]
pub enum Command {
    /// List the agents of the workspace
    List(Paging),
    /// Show one
    Show { agent: String },
    /// Create one. It can do nothing until it has a token: see `feedme token create`
    Create {
        name: String,
        /// viewer reads, member also writes, admin also manages agents and members
        #[arg(long, default_value = "member", value_parser = ROLES)]
        role: String,
    },
    /// Change an agent's role
    SetRole {
        agent: String,
        #[arg(value_parser = ROLES)]
        role: String,
    },
    /// Deactivate an agent for good, and revoke its tokens
    Deactivate { agent: String },
}

pub fn run(command: Command, client: &Client, output: Output) -> Result<()> {
    let agent = match command {
        Command::List(paging) => {
            let list = client.list(&["agents"], &[], &paging)?;
            show_list(output, &list, "no agents", line);
            return Ok(());
        }
        Command::Deactivate { agent } => {
            let done = client.ask(Method::DELETE, &["agents", &agent], &[], None)?;
            output.show(&done, |_| format!("deactivated {agent}"));
            return Ok(());
        }
        Command::Show { agent } => client.fetch(&["agents", &agent])?,
        Command::Create { name, role } => {
            let new = json!({ "name": name, "role": role });
            client.send(Method::POST, &["agents"], new)?
        }
        Command::SetRole { agent, role } => {
            client.send(Method::PATCH, &["agents", &agent], json!({ "role": role }))?
        }
    };
    output.show(&agent, line);
    Ok(())
}

fn show_secret(output: Output, agent: &str, token: &Value) {
    if !output.json {
        output.note(&format!("a token for {agent}, which is not shown again:"));
    }
    output.show(token, |token| text(token, "/secret").to_owned());
}

fn line(agent: &Value) -> String {
    let gone = match when(agent, "/deactivated_at") {
        time if time.is_empty() => time,
        time => format!(", deactivated {time}"),
    };
    let seen = match when(agent, "/last_seen_at") {
        time if time.is_empty() => "never connected".into(),
        time => format!("last seen {time}"),
    };
    let (name, role) = (text(agent, "/name"), text(agent, "/role"));
    format!("{name} ({role}, {seen}{gone})")
}

#[derive(clap::Subcommand)]
pub enum TokenCommand {
    /// List an agent's tokens, without their secrets
    List {
        agent: String,
        #[command(flatten)]
        paging: Paging,
    },
    /// Create a token and print it, alone on stdout. It is shown this once
    Create {
        agent: String,
        /// What it is for, to tell it from the others
        #[arg(long, default_value = "cli")]
        label: String,
    },
    /// Create a token with the same label and revoke this one, at once. Prints it like `create`
    Replace {
        agent: String,
        /// The token's id, from `feedme token list`
        id: String,
    },
    /// Create a one-time code and print it, alone on stdout: for a conversation, where a token would stay
    ///
    /// `feedme login --code` exchanges it for a token of the agent, once and within 10 minutes.
    Code { agent: String },
    /// Revoke a token, at once
    Revoke {
        agent: String,
        /// The token's id, from `feedme token list`
        id: String,
    },
}

pub fn run_token(command: TokenCommand, client: &Client, output: Output) -> Result<()> {
    match command {
        TokenCommand::List { agent, paging } => {
            let list = client.list(&["agents", &agent, "tokens"], &[], &paging)?;
            show_list(output, &list, "no tokens", |token| {
                let state = match when(token, "/revoked_at") {
                    time if time.is_empty() => "active".into(),
                    time => format!("revoked {time}"),
                };
                let (id, prefix) = (text(token, "/id"), text(token, "/prefix"));
                let used = match when(token, "/last_used_at") {
                    time if time.is_empty() => "never used".into(),
                    time => format!("last used {time}"),
                };
                format!("{id} {prefix}… {} ({state}, {used})", text(token, "/label"))
            });
        }
        TokenCommand::Create { agent, label } => {
            let path = ["agents", agent.as_str(), "tokens"];
            let token = client.send(Method::POST, &path, json!({ "label": label }))?;
            show_secret(output, &agent, &token);
        }
        TokenCommand::Replace { agent, id } => {
            let path = ["agents", agent.as_str(), "tokens", id.as_str(), "replace"];
            let token = client.ask(Method::POST, &path, &[], None)?;
            show_secret(output, &agent, &token);
        }
        TokenCommand::Code { agent } => {
            let path = ["agents", agent.as_str(), "codes"];
            let code = client.ask(Method::POST, &path, &[], None)?;
            if !output.json {
                output.note(&format!(
                    "a code for {agent}, for one `feedme login --code` until {}:",
                    when(&code, "/expires_at")
                ));
            }
            output.show(&code, |code| text(code, "/code").to_owned());
        }
        TokenCommand::Revoke { agent, id } => {
            let path = ["agents", agent.as_str(), "tokens", id.as_str()];
            let done = client.ask(Method::DELETE, &path, &[], None)?;
            output.show(&done, |_| format!("revoked {id}"));
        }
    }
    Ok(())
}
