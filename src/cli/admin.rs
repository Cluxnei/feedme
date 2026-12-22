use std::io::{BufRead, IsTerminal};

use anyhow::{Context, bail};
use clap::Subcommand;

use crate::service::{Actor, Role, agents, members, tokens, users, workspaces};
use crate::{App, Config, Language};

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    database: super::Database,
    #[command(subcommand)]
    command: Command,
}

/// Passwords are prompted for, or read from the first line of stdin when it is not a terminal.
#[derive(Subcommand)]
enum Command {
    /// Create the first user, an admin, and their workspace. Asks for a password
    Init {
        #[arg(long)]
        username: String,
        /// The name people see [default: the username]
        #[arg(long)]
        display_name: Option<String>,
        /// The first workspace's slug, as in its URL
        #[arg(long)]
        workspace: String,
        /// The first workspace's name [default: its slug]
        #[arg(long)]
        workspace_name: Option<String>,
        /// The language of the columns that its boards start with
        #[arg(long, value_enum, default_value = "en")]
        language: Language,
    },
    /// Create a user. Asks for a password
    CreateUser {
        #[arg(long)]
        username: String,
        /// The name people see [default: the username]
        #[arg(long)]
        display_name: Option<String>,
        /// Make them an instance admin
        #[arg(long)]
        admin: bool,
        /// Also add them to this workspace
        #[arg(long)]
        workspace: Option<String>,
        /// Their role in it
        #[arg(long, default_value = "member", requires = "workspace")]
        role: Role,
    },
    /// Set a user's password and sign them out everywhere. Asks for the new one
    ResetPassword {
        #[arg(long)]
        username: String,
    },
    /// Create a workspace
    CreateWorkspace {
        #[arg(long)]
        slug: String,
        /// The name people see [default: the slug]
        #[arg(long)]
        name: Option<String>,
        /// The language of the columns that its boards start with
        #[arg(long, value_enum, default_value = "en")]
        language: Language,
        /// The instance admin who creates it, and becomes its first admin
        #[arg(long = "as", value_name = "USERNAME")]
        acting: String,
    },
    /// Add a user to a workspace, or change their role in it
    SetMember {
        #[arg(long)]
        workspace: String,
        #[arg(long)]
        username: String,
        #[arg(long)]
        role: Role,
    },
    /// Remove a user from a workspace, and stop the agents they created there
    RemoveMember {
        #[arg(long)]
        workspace: String,
        #[arg(long)]
        username: String,
    },
    /// Create an agent and print its first API token, once
    CreateAgent {
        #[arg(long)]
        workspace: String,
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "member")]
        role: Role,
        /// The workspace admin who creates it, and answers for it
        #[arg(long = "as", value_name = "USERNAME")]
        acting: String,
    },
    #[command(flatten)]
    Moderation(super::moderation::Command),
}

pub fn run(args: Args) -> anyhow::Result<()> {
    let app = App::open(Config::new(args.database.prepared()?)).map_err(super::explain)?;
    let actor = Actor::System;
    match args.command {
        Command::Init {
            username,
            display_name,
            workspace,
            workspace_name,
            language,
        } => {
            let new = users::NewUser {
                username,
                display_name,
                password: read_password()?,
                is_admin: true,
            };
            let user = users::create_first_admin(&app, &actor, new).map_err(super::explain)?;
            println!("created admin {}", user.username);
            let name = workspace_name.as_deref().unwrap_or(&workspace);
            workspaces::create(&app, &Actor::user(user.id), &workspace, name, language)
                .map_err(super::explain)
                .context("the admin was created, but not the workspace: use create-workspace")?;
            println!("created workspace {workspace}");
        }
        Command::CreateUser {
            username,
            display_name,
            admin,
            workspace,
            role,
        } => {
            let new = users::NewUser {
                username,
                display_name,
                password: read_password()?,
                is_admin: admin,
            };
            let user = users::create(&app, &actor, new).map_err(super::explain)?;
            println!("created user {}", user.username);
            if let Some(workspace) = workspace {
                members::set(&app, &actor, &workspace, &user.username, role)
                    .map_err(super::explain)
                    .context("the user was created, but not added: use set-member")?;
                println!("added to {workspace} as {}", role.as_str());
            }
        }
        Command::ResetPassword { username } => {
            users::reset_password(&app, &actor, &username, &read_password()?)
                .map_err(super::explain)?;
            println!("password changed, and {username} signed out everywhere");
        }
        Command::CreateWorkspace {
            slug,
            name,
            language,
            acting,
        } => {
            let user = users::by_username(&app, &actor, &acting).map_err(super::explain)?;
            let name = name.as_deref().unwrap_or(&slug);
            workspaces::create(&app, &Actor::user(user.id), &slug, name, language)
                .map_err(super::explain)?;
            println!("created workspace {slug}");
        }
        Command::SetMember {
            workspace,
            username,
            role,
        } => {
            members::set(&app, &actor, &workspace, &username, role).map_err(super::explain)?;
            println!("{username} is a {} of {workspace}", role.as_str());
        }
        Command::RemoveMember {
            workspace,
            username,
        } => {
            let removed =
                members::remove(&app, &actor, &workspace, &username).map_err(super::explain)?;
            println!("removed {username} from {workspace}");
            for agent in removed.agents {
                println!("revoked the tokens of the agent {}", agent.name);
            }
        }
        Command::CreateAgent {
            workspace,
            name,
            role,
            acting,
        } => {
            let user = users::by_username(&app, &actor, &acting).map_err(super::explain)?;
            let actor = Actor::user(user.id);
            let agent =
                agents::create(&app, &actor, &workspace, &name, role).map_err(super::explain)?;
            let created = tokens::create(&app, &actor, &workspace, &agent.id, "cli")
                .map_err(super::explain)?;
            // The token alone on stdout, so that it can be piped to where it is kept.
            eprintln!("created agent {name}. Its token, which will not be shown again:");
            println!("{}", created.secret);
        }
        Command::Moderation(command) => {
            super::moderation::run(&app, command).map_err(super::explain)?;
        }
    }
    Ok(())
}

/// Never an argument: those end up in the shell's history and the process list.
fn read_password() -> anyhow::Result<String> {
    if std::io::stdin().is_terminal() {
        let password = rpassword::prompt_password("Password: ")?;
        if rpassword::prompt_password("Again: ")? != password {
            bail!("the passwords do not match");
        }
        return Ok(password);
    }
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    let password = line.trim_end_matches(['\r', '\n']);
    if password.is_empty() {
        bail!("no password on stdin");
    }
    Ok(password.to_owned())
}
