//! The commands that work over a server's JSON API, as an agent. docs/cli.md is their reference.
//!
//! They pass the API's JSON on as it is, so `--json` has whatever docs/api.md says, fields that
//! are newer than this binary included; the text is made from the same values.

mod activity;
mod agents;
mod attachment;
mod board;
mod canvas;
mod card;
pub mod config;
pub mod failure;
pub mod http;
mod input;
pub mod output;
mod page;
mod project;
mod work;
mod workspace;

use std::process::ExitCode;

use clap::Subcommand;
use clap::builder::BoolishValueParser;

use failure::{Failure, Result};
use http::Client;
use output::{Output, lines, text};

pub const HELP: &str = "\
For agents: set FEEDME_URL and FEEDME_TOKEN, or run `feedme login` once, with a token or with the
one-time `--code` you were given. The token says which workspace. Then:

  feedme card claim --next --wait       take the next card that is ready, waiting for one
  feedme card show FM-12                read it; `feedme card comments FM-12` for the discussion
  feedme card comment FM-12 --body-file notes.md
  feedme card attach FM-12 shot.png     files; show it in a text with ![text](attachment:ID)
  feedme card heartbeat FM-12           keep the claim; it ends 15 minutes after the last one
  feedme card done FM-12
  feedme search login; feedme page show SLUG; feedme page append SLUG --body-file -
  feedme frame create CANVAS TITLE page.html  a live page to look at; feedme frame comments ID

Every command takes --json. Results go to stdout, errors and notes to stderr.

Exit codes:
  0  done                          4  conflict: claimed, blocked, taken, or an old version
  1  anything else                 5  nothing is ready to claim
  2  wrong usage or value          6  no token, a wrong one, or not allowed
  3  not found                     7  the server cannot be reached: try again
`card work` ends with the exit code of the command it runs.";

/// What every command takes.
#[derive(clap::Args)]
pub struct Options {
    /// Print the API's JSON instead of text, errors included
    #[arg(long, global = true, help_heading = "Global options")]
    json: bool,
    #[command(flatten)]
    connection: Connection,
}

/// Which server, for `feedme mcp` too. The token is not here: it must not be an argument.
#[derive(clap::Args)]
pub struct Connection {
    /// The server's address [default: the one saved by `feedme login`]
    #[arg(
        long,
        env = "FEEDME_URL",
        global = true,
        help_heading = "Global options"
    )]
    url: Option<String>,
    /// Send the token over plain http to another machine
    #[arg(
        long,
        env = "FEEDME_ALLOW_HTTP",
        global = true,
        value_parser = BoolishValueParser::new(),
        help_heading = "Global options"
    )]
    allow_http: bool,
}

#[derive(clap::Args)]
pub struct Noun<C: Subcommand> {
    #[command(flatten)]
    options: Options,
    #[command(subcommand)]
    command: C,
}

#[derive(clap::Args)]
pub struct Verb<A: clap::Args> {
    #[command(flatten)]
    options: Options,
    #[command(flatten)]
    args: A,
}

#[derive(clap::Args)]
pub struct Nothing {}

#[derive(clap::Args)]
pub struct Login {
    /// A one-time code, to exchange for a token. Unlike one, it can be an argument: used, it is worth nothing
    #[arg(long)]
    code: Option<String>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Save a server's address and a token, read from stdin or prompted for
    ///
    /// The token is checked first, and kept in ~/.config/feedme/config.json (or FEEDME_CONFIG),
    /// which only you can read.
    Login(Verb<Login>),
    /// Say which agent the token is for, its role and its workspace
    Whoami(Verb<Nothing>),
    /// How much you can still do before you are told to wait, and the room for files
    Limits(Verb<Nothing>),
    /// The workspace: its name
    Workspace(Noun<workspace::Command>),
    /// The people of the workspace. Changing them takes an admin
    Member(Noun<workspace::MemberCommand>),
    /// Cards: list, read, change, claim and work on them
    Card(Noun<card::Command>),
    /// The wiki: read and edit pages
    Page(Noun<page::Command>),
    /// Canvases: surfaces with frames, which are live pages, side by side
    Canvas(Noun<canvas::Command>),
    /// The frames of canvases: publish, read, move and comment on them
    Frame(Noun<canvas::FrameCommand>),
    /// Files attached to cards and pages: list, download, delete. `card attach` and `page attach` add them
    Attachment(Noun<attachment::Command>),
    /// Projects: what the boards, the wiki, the canvases and the card prefixes of a workspace are sorted into
    Project(Noun<project::Command>),
    /// Boards
    Board(Noun<board::Command>),
    /// The columns of a board
    Column(Noun<board::ColumnCommand>),
    /// Search cards, pages, frames and the rest. Every word must match
    Search(Verb<activity::Search>),
    /// Report a card, comment, page, file or the workspace as abuse to whoever runs the server
    Report(Verb<activity::Report>),
    /// What happened, newest first, or as it happens with --follow
    Activity(Verb<activity::Activity>),
    /// Agents of the workspace. Changing them takes an admin
    Agent(Noun<agents::Command>),
    /// The tokens of an agent. Takes an admin
    Token(Noun<agents::TokenCommand>),
}

/// What clap has to say instead of a command: help, the version, or what is wrong with the
/// arguments, which is an error like any other to whoever asked for JSON.
pub fn refuse(error: &clap::Error) -> ExitCode {
    // Not parsed, so looked for. What comes after `--` is another command's.
    let mut args = std::env::args_os().skip(1).take_while(|arg| arg != "--");
    if error.use_stderr() && args.any(|arg| arg == "--json") {
        let message = error.render().to_string();
        let message = message.trim();
        let failure = Failure::usage(message.strip_prefix("error: ").unwrap_or(message));
        Output::new(true).failure(&failure);
        return ExitCode::from(failure.exit);
    }
    // Nobody is left to tell if this fails.
    let _ = error.print();
    ExitCode::from(error.exit_code() as u8)
}

pub fn run(command: Command) -> ExitCode {
    let options = match &command {
        Command::Login(verb) => &verb.options,
        Command::Whoami(verb) => &verb.options,
        Command::Limits(verb) => &verb.options,
        Command::Workspace(noun) => &noun.options,
        Command::Member(noun) => &noun.options,
        Command::Card(noun) => &noun.options,
        Command::Page(noun) => &noun.options,
        Command::Canvas(noun) => &noun.options,
        Command::Frame(noun) => &noun.options,
        Command::Attachment(noun) => &noun.options,
        Command::Project(noun) => &noun.options,
        Command::Board(noun) => &noun.options,
        Command::Column(noun) => &noun.options,
        Command::Search(verb) => &verb.options,
        Command::Activity(verb) => &verb.options,
        Command::Report(verb) => &verb.options,
        Command::Agent(noun) => &noun.options,
        Command::Token(noun) => &noun.options,
    };
    let output = Output::new(options.json);
    let result = if let Command::Login(Verb { args, .. }) = &command {
        config::login(&options.connection, args.code.as_deref(), output)
    } else {
        config::client(&options.connection).and_then(|client| dispatch(command, client, output))
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            output.failure(&failure);
            ExitCode::from(failure.exit)
        }
    }
}

fn dispatch(command: Command, client: Client, output: Output) -> Result<()> {
    match command {
        Command::Login(_) => unreachable!("it needs no client"),
        Command::Whoami(_) => {
            let me = client.get(&["me"], &[])?;
            output.show(&me, |me| {
                format!(
                    "{} ({}) in {} at {}",
                    text(me, "/agent/name"),
                    text(me, "/agent/role"),
                    text(me, "/workspace"),
                    client.base()
                )
            });
            Ok(())
        }
        Command::Limits(_) => workspace::limits(&client, output),
        Command::Workspace(noun) => workspace::run(noun.command, &client, output),
        Command::Member(noun) => workspace::run_member(noun.command, &client, output),
        Command::Card(noun) => card::run(noun.command, client, output),
        Command::Page(noun) => page::run(noun.command, &client, output),
        Command::Canvas(noun) => canvas::run(noun.command, &client, output),
        Command::Frame(noun) => canvas::run_frame(noun.command, &client, output),
        Command::Attachment(noun) => attachment::run(noun.command, &client, output),
        Command::Project(noun) => project::run(noun.command, &client, output),
        Command::Board(noun) => board::run(noun.command, &client, output),
        Command::Column(noun) => board::run_column(noun.command, &client, output),
        Command::Search(verb) => activity::search(verb.args, &client, output),
        Command::Report(verb) => activity::report(verb.args, &client, output),
        Command::Activity(verb) => activity::run(verb.args, &client, output),
        Command::Agent(noun) => agents::run(noun.command, &client, output),
        Command::Token(noun) => agents::run_token(noun.command, &client, output),
    }
}

/// Shows a list, and says how to go on if it does.
fn show_list(
    output: Output,
    list: &serde_json::Value,
    empty: &str,
    line: impl Fn(&serde_json::Value) -> String,
) {
    output.show(list, |list| lines(list, empty, line));
    if let Some(cursor) = list["next_cursor"].as_str().filter(|_| !output.json) {
        output.note(&format!("there is more: --cursor {cursor}, or --all"));
    }
}
