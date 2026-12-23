use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

use anyhow::{Context, bail};
use clap::Subcommand;

use super::storage::{Backend, Storage};
use crate::db::Home;
use crate::service::attachments::cleaning;
use crate::service::{
    Actor, Role, agents, database, members, tasks, tokens, upkeep, users, workspaces,
};
use crate::{App, Config, Language, backup, split};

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
    /// Copy every attached file from one storage to another, and check each
    ///
    /// Both are set as for `serve`. Copy while feedme runs, stop it, copy again for what came meanwhile,
    /// and start it with the new FEEDME_STORAGE. It can be stopped and run again: what was copied is
    /// checked, and not sent twice. Nothing is deleted from where the files come from.
    CopyFiles {
        #[arg(long, value_enum)]
        from: Backend,
        #[arg(long, value_enum)]
        to: Backend,
        #[command(flatten)]
        storage: Storage,
    },
    /// Delete the bytes of removed files now, instead of some weeks after
    ///
    /// For a file that should never have been attached, or to have room. A database restored from a backup
    /// will not find them.
    DeleteRemovedFiles {
        #[command(flatten)]
        storage: Storage,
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
    /// Copy the databases to a new folder while feedme runs, and check each copy
    ///
    /// The folder can take the place of the data of an instance, with the attached files, which are not in it. If a
    /// workspace cannot be copied, the others are, and this exits with 1.
    Backup {
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
    },
    /// Put a backup in the place of the databases, with the server stopped
    ///
    /// What was there goes to the folder `replaced` beside them. Everything written since the backup is only there from
    /// then on, and what was revoked since is valid again: look through members, agents and tokens.
    Restore {
        /// A folder that `backup` made, or a database of feedme 1, which is converted at the next start
        #[arg(long, value_name = "PATH")]
        from: PathBuf,
    },
    /// Open every workspace, and list what needs somebody: files that do not open, and changes that wait for one
    ///
    /// Exits with 1 if there is any.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// The change from the one database of feedme 1 to a file for each workspace, and back
    ///
    /// It happens by itself when feedme 2 first starts on the data of a feedme 1.
    #[command(subcommand)]
    Split(Split),
    /// What the database is doing: what is wrong first, then sizes, waits and the statements that take longest
    ///
    /// The server saves it every minute, with what it counted since it started. The sizes are those of now.
    Database {
        /// Size the tables and indexes now, which reads the whole file. The server does it once a day, up to 2 GB
        #[arg(long)]
        tables: bool,
        /// As JSON, for a script
        #[arg(long)]
        json: bool,
    },
    #[command(flatten)]
    Moderation(super::moderation::Command),
}

#[derive(Subcommand)]
enum Split {
    /// Try the conversion on a database of feedme 1, a backup say, and check all of it. Changes nothing
    ///
    /// It needs three times its size free beside it.
    Check {
        /// [default: the one that would be converted]
        file: Option<PathBuf>,
    },
    /// Go back to feedme 1, with everything written since. Stop the server first, and start feedme 1 after
    ///
    /// Makes one database in the place of the old one. What feedme 2 had is kept in the folder `undone`.
    Undo,
    /// Delete the old databases of feedme 1, and what converting and going back left. Says what, and asks
    ///
    /// The folders `undone` have what feedme 2 had each time that `undo` was run. What has such a name and is not
    /// provably feedme's is named, and stays.
    Forget {
        /// Do not ask
        #[arg(long)]
        yes: bool,
    },
}

pub fn run(args: Args) -> anyhow::Result<()> {
    let database = args.database.path.clone();
    match &args.command {
        // The only ones that may find nothing here: they make an instance, or are about another file.
        Command::Init { .. } | Command::Restore { .. } => drop(args.database.prepared()?),
        Command::Split(Split::Check { file: Some(_) }) => {}
        _ => require_instance(&Home::new(&database))?,
    }
    // These come before there is an instance, or end it.
    match &args.command {
        Command::Split(Split::Check { file }) => {
            let report = split::check(file.as_ref().unwrap_or(&database));
            print_report(&report.map_err(super::explain)?);
            println!("it can be converted: every row is accounted for. Nothing was changed");
            return Ok(());
        }
        Command::Restore { from } => {
            let home = Home::new(&database);
            let restored = backup::restore(&home, from).map_err(super::explain)?;
            println!("restored {} databases", restored.databases);
            if let Some(replaced) = restored.replaced {
                println!("what was there before is in {}", replaced.display());
            }
            return Ok(());
        }
        Command::Split(Split::Forget { yes }) => return forget(&Home::new(&database), *yes),
        _ => {}
    }
    let mut config = Config::new(database.clone());
    if let Command::DeleteRemovedFiles { storage } = &args.command {
        config.storage = storage.config(storage.storage, &database)?;
    }
    // This process is not the one to be told of.
    config.watch.on = false;
    let app = App::open(config).map_err(super::explain)?;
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
        Command::CopyFiles { from, to, storage } => {
            if from == to {
                bail!("--from and --to are the same");
            }
            let open = |backend| storage.config(backend, &database)?.open();
            let (from, to) = (open(from)?, open(to)?);
            let mut shown = std::time::Instant::now();
            let done = cleaning::copy(&app, &*from, &*to, |done| {
                if shown.elapsed().as_secs() >= 5 {
                    shown = std::time::Instant::now();
                    eprintln!("{} copied, {} there already", done.copied, done.there);
                }
            });
            let done = done
                .map_err(super::explain)
                .context("stopped: run it again to go on")?;
            println!(
                "{} copied, {} there already, all checked",
                done.copied, done.there
            );
            if !done.bad.is_empty() {
                let bad = done.bad.join("\n  ");
                bail!("missing or damaged where they come from, by id:\n  {bad}");
            }
        }
        Command::DeleteRemovedFiles { .. } => {
            let deleted = cleaning::delete_due(&app, true).map_err(super::explain)?;
            println!("deleted {deleted} files");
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
        Command::Backup { to } => {
            let made = backup::make(&app, &to).map_err(super::explain)?;
            println!("copied {} databases to {}", made.files.len(), to.display());
            for failed in &made.failed {
                eprintln!(
                    "workspace {} was not copied: {}",
                    failed.workspace, failed.why
                );
            }
            if !made.failed.is_empty() {
                bail!("{} workspaces are not in this backup", made.failed.len());
            }
        }
        Command::Status { json } => return status(&app, json),
        // Done above.
        Command::Restore { .. } => {}
        Command::Split(_) => {
            // What still waits for a file is done first, or refused.
            tasks::run_due(&app).map_err(super::explain)?;
            drop(app);
            let report = split::undo(&Home::new(&database)).map_err(super::explain)?;
            print_report(&report);
            println!(
                "{} is a database of feedme 1 again: start feedme 1 on it. What feedme 2 had is in the folder \
                 `undone`",
                database.display()
            );
        }
        Command::Database { tables, json } => {
            let report = database::kept(&app, &actor, tables).map_err(super::explain)?;
            super::database::show(&report, json)?;
        }
        Command::Moderation(command) => {
            super::moderation::run(&app, command).map_err(super::explain)?;
        }
    }
    Ok(())
}

/// A new instance in the place of one that is somewhere else would look as if all were well: `backup` would copy it.
fn require_instance(home: &Home) -> anyhow::Result<()> {
    if home.has_instance().map_err(super::explain)? {
        return Ok(());
    }
    let folder = home.folder();
    bail!(
        "there is no feedme in {}: it has no platform.db. Say where it is with --db or FEEDME_DB, as for `feedme serve`, \
         or make one there with `feedme admin init`. Nothing was changed",
        std::path::absolute(&folder).unwrap_or(folder).display()
    )
}

fn print_report(report: &split::Report) {
    for (table, rows) in &report.rows {
        println!("{rows:>9} {table}");
    }
    println!("{:>9} files of workspaces", report.workspaces);
}

fn forget(home: &Home, yes: bool) -> anyhow::Result<()> {
    let left = split::forgettable(home).map_err(super::explain)?;
    let list = |found: &[(PathBuf, u64)]| {
        for (path, bytes) in found {
            println!("  {} ({} MB)", path.display(), bytes.div_ceil(1024 * 1024));
        }
    };
    if !left.others.is_empty() {
        println!(
            "this stays, since nothing shows that feedme made it. Look at it, and delete it yourself:"
        );
        list(&left.others);
    }
    if left.ours.is_empty() {
        println!("there is nothing left of feedme 1 that feedme can delete");
        return Ok(());
    }
    println!("this deletes, for good:");
    list(&left.ours);
    println!("going back to feedme 1 is still possible after it, with `split undo`");
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!("nothing was deleted: say --yes to delete them");
        }
        print!("Delete them? [y/N] ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !answer.trim().eq_ignore_ascii_case("y") {
            println!("nothing was deleted");
            return Ok(());
        }
    }
    split::forget(home).map_err(super::explain)?;
    println!("deleted");
    Ok(())
}

fn status(app: &App, json: bool) -> anyhow::Result<()> {
    let status = upkeep::status(app).map_err(super::explain)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&status)?);
    } else {
        println!("{} workspaces", status.workspaces);
        for (slug, why) in &status.closed {
            println!("workspace {slug} does not open: {why}");
        }
        for late in &status.late {
            println!(
                "{} changes wait for the workspace {}, tried {} times: {}",
                late.tasks,
                late.workspace,
                late.attempts,
                late.last_error.as_deref().unwrap_or("not tried yet"),
            );
        }
        for name in &status.strangers {
            println!("workspaces/{name} is no workspace's");
        }
    }
    if !status.closed.is_empty() || !status.late.is_empty() {
        bail!(
            "this instance needs somebody: see docs/operations.md, \"A workspace that does not open\""
        );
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
