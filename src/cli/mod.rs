//! The command line. `admin` works directly on the database files, as the operator who holds them.
//! The commands for agents, in `remote`, talk to a server's API instead.

/// `std`'s panic when nobody reads any more, as after `| head -1`. These go on without a word instead: what a command does
/// does not depend on who reads it, and its exit code still says how it went. Here first, for all the modules below.
macro_rules! println {
    ($($what:tt)*) => { $crate::cli::tell(&mut std::io::stdout(), format_args!("{}\n", format_args!($($what)*))) };
}
macro_rules! print {
    ($($what:tt)*) => { $crate::cli::tell(&mut std::io::stdout(), format_args!($($what)*)) };
}
macro_rules! eprintln {
    ($($what:tt)*) => { $crate::cli::tell(&mut std::io::stderr(), format_args!("{}\n", format_args!($($what)*))) };
}

mod admin;
mod database;
mod mcp;
mod moderation;
mod overview;
mod remote;
mod serve;
mod storage;

pub use remote::http::agent as http_agent;

use std::collections::BTreeSet;
use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{ArgMatches, CommandFactory, FromArgMatches, Parser, Subcommand};
use clap_complete::Shell;

use crate::os;
use crate::service::suspensions::Kind;

const PRIVACY: &str = "\
feedme sends nothing about its use to its makers or to anybody else: no telemetry, no check for updates.
A server counts how it is used in its own database, for its own admins (`feedme admin overview`), and
`serve --overview false` turns that off.";

#[derive(Parser)]
#[command(
    name = "feedme",
    version,
    about = "Agent-first board and wiki",
    after_help = format!("{}\n\n{PRIVACY}", remote::HELP)
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server
    Serve(serve::Args),
    /// Bridge an MCP client on stdio to a server's /mcp
    Mcp(mcp::Args),
    /// Set up and administer an instance, directly on its databases
    Admin(admin::Args),
    #[command(flatten)]
    Remote(remote::Command),
    /// Print a shell's completion script, to be sourced or put where the shell looks for them
    Completions { shell: Shell },
}

#[derive(clap::Args)]
struct Database {
    /// Where the data is: `platform.db` and the folder `workspaces`, beside this path, made if missing. It is what the
    /// one database of feedme 1 was called, and one that is still there is converted
    #[arg(long = "db", env = "FEEDME_DB", default_value = "data/feedme.db")]
    path: PathBuf,
}

impl Database {
    /// Creates the folder if missing. The files in it hold password hashes and what people wrote, so only their owner
    /// can read them (`os::private_file`).
    fn prepared(&self) -> anyhow::Result<PathBuf> {
        if let Some(parent) = self.path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|error| anyhow::anyhow!("cannot create {}: {error}", parent.display()))?;
        }
        Ok(self.path.clone())
    }
}

pub fn run() -> ExitCode {
    os::prepare_terminal();
    let parsed = Cli::command().try_get_matches().and_then(|matches| {
        remote::http::asks_for(named(&matches));
        Cli::from_arg_matches(&matches).map_err(|error| error.format(&mut Cli::command()))
    });
    let cli = match parsed {
        Ok(cli) => cli,
        Err(error) => return remote::refuse(&error),
    };
    let result = match cli.command {
        Command::Serve(args) => serve::run(args),
        Command::Mcp(args) => return mcp::run(args),
        Command::Admin(args) => admin::run(args),
        // These have exit codes of their own.
        Command::Remote(command) => return remote::run(command),
        Command::Completions { shell } => {
            let mut script = Vec::new();
            clap_complete::generate(shell, &mut Cli::command(), "feedme", &mut script);
            print!("{}", String::from_utf8_lossy(&script));
            Ok(())
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Writes for whoever reads. That they left is no error; that a disk is full is one.
fn tell(to: &mut dyn Write, what: std::fmt::Arguments) {
    let written = to.write_all(what.to_string().as_bytes());
    if let Err(error) = written.and_then(|()| to.flush())
        && error.kind() != ErrorKind::BrokenPipe
    {
        panic!("cannot write what there is to say: {error}");
    }
}

/// An internal error's own message says nothing: show its cause. And the one for who is suspended is written for
/// their agents, where whoever runs the instance named them, or their workspace.
fn explain(error: crate::Error) -> anyhow::Error {
    match error {
        crate::Error::Suspended(notice) => {
            let until = notice.until.map(|at| format!(" until {}", at.rfc3339()));
            let reason = notice.reason.as_deref().unwrap_or("not given");
            let (who, next) = match notice.subject {
                Kind::User => ("who was named with --as", "Name another admin"),
                Kind::Agent => ("the agent", "`feedme admin reinstate agent` ends it"),
                Kind::Workspace => (
                    "the workspace",
                    "`feedme admin reinstate workspace` ends it",
                ),
            };
            anyhow::anyhow!(
                "{who} is suspended{}. The reason: {}. The reference: {}. {next}",
                until.unwrap_or_default(),
                reason.trim_end_matches('.'),
                notice.reference
            )
        }
        crate::Error::Internal(cause)
        | crate::Error::StorageDown(cause)
        | crate::Error::WorkspaceUnavailable(cause) => cause,
        other => other.into(),
    }
}

/// `card list`, without what was given to it.
fn named(matches: &ArgMatches) -> String {
    let mut names = Vec::new();
    let mut matches = matches;
    while let Some((name, inner)) = matches.subcommand() {
        names.push(name);
        matches = inner;
    }
    names.join(" ")
}

/// The commands that ask a server's API, as `named` has them.
pub(crate) fn operations() -> BTreeSet<String> {
    fn add(command: &clap::Command, before: &str, names: &mut BTreeSet<String>) {
        let name = format!("{before}{}", command.get_name());
        if !command.has_subcommands() {
            names.insert(name);
            return;
        }
        for inner in command.get_subcommands() {
            add(inner, &format!("{name} "), names);
        }
    }
    let here = ["serve", "admin", "completions", "mcp"];
    let mut names = BTreeSet::new();
    for command in Cli::command().get_subcommands() {
        if !here.contains(&command.get_name()) {
            add(command, "", &mut names);
        }
    }
    names
}

/// Every command and argument there is, for the tests that must cover all of them.
pub fn command() -> clap::Command {
    Cli::command()
}
