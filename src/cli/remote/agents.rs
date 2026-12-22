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

fn line(agent: &Value) -> String {
    let gone = match when(agent, "/deactivated_at") {
        time if time.is_empty() => time,
        time => format!(", deactivated {time}"),
    };
    format!("{} ({}{gone})", text(agent, "/name"), text(agent, "/role"))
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
                format!("{id} {prefix}… {} ({state})", text(token, "/label"))
            });
        }
        TokenCommand::Create { agent, label } => {
            let path = ["agents", agent.as_str(), "tokens"];
            let token = client.send(Method::POST, &path, json!({ "label": label }))?;
            if !output.json {
                output.note(&format!("a token for {agent}, which is not shown again:"));
            }
            output.show(&token, |token| text(token, "/secret").to_owned());
        }
        TokenCommand::Revoke { agent, id } => {
            let path = ["agents", agent.as_str(), "tokens", id.as_str()];
            let done = client.ask(Method::DELETE, &path, &[], None)?;
            output.show(&done, |_| format!("revoked {id}"));
        }
    }
    Ok(())
}
