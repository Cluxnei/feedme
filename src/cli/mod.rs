//! The command line. `admin` works directly on the database file, as the operator who holds it.
//! Commands for agents will talk to a server's API instead, in modules of their own.

mod admin;
mod mcp;
mod serve;

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "feedme", version, about = "Agent-first board and wiki")]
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
    /// Set up and administer an instance, directly on its database
    Admin(admin::Args),
}

#[derive(clap::Args)]
struct Database {
    /// The SQLite database file, created if missing
    #[arg(long = "db", env = "FEEDME_DB", default_value = "data/feedme.db")]
    path: PathBuf,
}

impl Database {
    /// Creates the file and its directory if missing. The file holds password hashes, so only its
    /// owner can read it; SQLite gives its companions (-wal, -shm) the same permissions.
    fn prepared(&self) -> anyhow::Result<PathBuf> {
        if let Some(parent) = self.path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|error| anyhow::anyhow!("cannot create {}: {error}", parent.display()))?;
        }
        OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)
            .map_err(|error| anyhow::anyhow!("cannot open {}: {error}", self.path.display()))?;
        Ok(self.path.clone())
    }
}

pub fn run() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Serve(args) => serve::run(args),
        Command::Mcp(args) => mcp::run(args),
        Command::Admin(args) => admin::run(args),
    }
}

/// An internal error's own message says nothing: show its cause.
fn explain(error: crate::Error) -> anyhow::Error {
    match error {
        crate::Error::Internal(cause) => cause,
        other => other.into(),
    }
}
