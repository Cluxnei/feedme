//! The workspace itself: its name, its people, and how far the agent is from the limits.

use serde_json::{Value, json};
use ureq::http::Method;

use super::agents::ROLES;
use super::failure::Result;
use super::http::{Client, Paging};
use super::output::{Output, text};
use super::show_list;
use crate::service::attachments;

#[derive(clap::Subcommand)]
pub enum Command {
    /// Show the workspace of the token
    Show,
    /// Change the name that people see. Its address stays. Takes an admin
    Rename { name: String },
}

pub fn run(command: Command, client: &Client, output: Output) -> Result<()> {
    let workspace = match command {
        Command::Show => client.fetch(&[])?,
        Command::Rename { name } => client.send(Method::PATCH, &[], json!({ "name": name }))?,
    };
    output.show(&workspace, |workspace| {
        format!(
            "{} ({})",
            text(workspace, "/name"),
            text(workspace, "/slug")
        )
    });
    Ok(())
}

#[derive(clap::Subcommand)]
pub enum MemberCommand {
    /// List the people of the workspace, by username
    List(Paging),
    /// Show one
    Show { username: String },
    /// Change the role of somebody who is in the workspace. Takes an admin
    SetRole {
        username: String,
        #[arg(value_parser = ROLES)]
        role: String,
    },
    /// Remove somebody from the workspace, and stop the agents they created there. Takes an admin
    Remove { username: String },
}

pub fn run_member(command: MemberCommand, client: &Client, output: Output) -> Result<()> {
    let member = match command {
        MemberCommand::List(paging) => {
            let list = client.list(&["members"], &[], &paging)?;
            show_list(output, &list, "no people", line);
            return Ok(());
        }
        MemberCommand::Remove { username } => {
            let done = client.ask(Method::DELETE, &["members", &username], &[], None)?;
            output.show(&done, |done| {
                let mut out = format!("removed {username}");
                for agent in done["agents"].as_array().into_iter().flatten() {
                    out += &format!("\nrevoked the tokens of {}", text(agent, "/name"));
                    let cards = agent["released"].as_array().into_iter().flatten();
                    let cards: Vec<&str> = cards.filter_map(Value::as_str).collect();
                    if !cards.is_empty() {
                        out += &format!(", and released {}", cards.join(", "));
                    }
                }
                out
            });
            return Ok(());
        }
        MemberCommand::Show { username } => client.fetch(&["members", &username])?,
        MemberCommand::SetRole { username, role } => {
            let path = ["members", username.as_str()];
            client.send(Method::PATCH, &path, json!({ "role": role }))?
        }
    };
    output.show(&member, line);
    Ok(())
}

fn line(member: &Value) -> String {
    let (username, name) = (text(member, "/username"), text(member, "/display_name"));
    format!("{username} ({}) {name}", text(member, "/role"))
}

pub fn limits(client: &Client, output: Output) -> Result<()> {
    let limits = client.get(&["me", "limits"], &[])?;
    output.show(&limits, |limits| {
        let count = |of: &str, what: &str| {
            let allowance = &limits[of][what];
            match allowance["left"].as_u64() {
                Some(left) => format!("{left} left now, and {} a minute", allowance["per_minute"]),
                None => "no limit".into(),
            }
        };
        let mb = |what: &str| {
            let bytes = limits["files"][what].as_u64().unwrap_or_default();
            attachments::megabytes(bytes)
        };
        let removed = match mb("removed").as_str() {
            "0" => String::new(),
            removed => format!(", and removed ones that are still to be deleted {removed} MB"),
        };
        format!(
            "your requests: {}\nyour changes: {}\nrequests of all agents here: {}\n\
             changes of everyone here: {}\nfiles: {} of {} MB, up to {} MB each{removed}",
            count("own", "requests"),
            count("own", "writes"),
            count("workspace", "requests"),
            count("workspace", "writes"),
            mb("used"),
            mb("max_total"),
            mb("max_file"),
        )
    });
    Ok(())
}
