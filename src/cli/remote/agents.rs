//! Agents and their tokens, for an agent that is an admin.

use serde_json::{Value, json};
use ureq::http::Method;

use super::failure::{CONFLICT, Failure, NOT_FOUND, Result};
use super::http::{Client, Paging};
use super::output::{Output, text, when};
use super::show_list;
use crate::Language;
use crate::ui::connect::{Access, instructions};

pub const ROLES: [&str; 3] = ["viewer", "member", "admin"];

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
    /// Create an agent and print what to paste into its conversation, so that it connects itself
    ///
    /// The text has a one-time code, good for 10 minutes, and never a token. `feedme agent show` says
    /// when the agent was first seen. Run again for an agent that never connected, it gives a new code.
    Connect {
        name: String,
        /// viewer reads, member also writes, admin also manages agents and members [default: member]
        #[arg(long, value_parser = ROLES)]
        role: Option<String>,
        /// For an agent that has connected before: on another machine, or after its token was lost
        #[arg(long, conflicts_with = "role")]
        again: bool,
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
        Command::Connect { name, role, again } => {
            return connect(client, output, &name, role.as_deref(), again);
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

fn connect(
    client: &Client,
    output: Output,
    name: &str,
    role: Option<&str>,
    again: bool,
) -> Result<()> {
    let agent = match client.fetch(&["agents", name]) {
        Ok(agent) => {
            let has = text(&agent, "/role");
            if !again && !agent["last_seen_at"].is_null() {
                let message = format!("{name} has connected before. --again gives it a new code");
                return Err(Failure::new(CONFLICT, "conflict", message));
            }
            if role.is_some_and(|role| role != has) {
                let message = format!("{name} is there already, as {has}: see `agent set-role`");
                return Err(Failure::new(CONFLICT, "conflict", message));
            }
            agent
        }
        Err(failure) if failure.exit == NOT_FOUND && !again => {
            let new = json!({ "name": name, "role": role.unwrap_or("member") });
            client.send(Method::POST, &["agents"], new)?
        }
        Err(failure) => return Err(failure),
    };
    let code = client.ask(Method::POST, &["agents", name, "codes"], &[], None)?;
    // A server from before there were projects does not know them, and has nothing to say of them.
    let several_projects = match client.fetch(&["projects"]) {
        Ok(projects) => projects["items"]
            .as_array()
            .is_some_and(|all| all.len() > 1),
        Err(failure) if failure.exit == NOT_FOUND => false,
        Err(failure) => return Err(failure),
    };
    let instructions = instructions(
        Language::English,
        &Access {
            url: client.base(),
            exposed: client.is_exposed(),
            // It is for a conversation, which is no place for one.
            token: "",
            code: text(&code, "/code"),
            several_projects,
        },
    );
    if !output.json {
        output.note(&format!(
            "paste this into {name}'s conversation. Its code works once, until {}:",
            when(&code, "/expires_at")
        ));
    }
    let answer = json!({
        "agent": agent,
        "code": code["code"],
        "expires_at": code["expires_at"],
        "instructions": instructions,
    });
    output.show(&answer, |_| instructions.clone());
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
    format!("{name} ({role}{gone}, {seen})")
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
