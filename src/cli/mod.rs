//! The command line. `admin` works directly on the database files, as the operator who holds them.
//! The commands for agents, in `remote`, talk to a server's API instead.

mod admin;
mod mcp;
mod moderation;
mod remote;
mod serve;
mod storage;

pub use remote::http::agent as http_agent;

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;

use crate::os;

#[derive(Parser)]
#[command(
    name = "feedme",
    version,
    about = "Agent-first board and wiki",
    after_help = remote::HELP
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
    let cli = match Cli::try_parse() {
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
            std::io::stdout().write_all(&script).map_err(Into::into)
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

/// An internal error's own message says nothing: show its cause.
fn explain(error: crate::Error) -> anyhow::Error {
    match error {
        crate::Error::Internal(cause)
        | crate::Error::StorageDown(cause)
        | crate::Error::WorkspaceUnavailable(cause) => cause,
        other => other.into(),
    }
}

/// Every command and argument there is, for the tests that must cover all of them.
pub fn command() -> clap::Command {
    Cli::command()
}
