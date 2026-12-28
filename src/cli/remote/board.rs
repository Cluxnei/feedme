//! Boards and their columns.

use serde_json::{Value, json};
use ureq::http::Method;

use super::failure::{Failure, NOT_FOUND, Result};
use super::http::{Client, Paging};
use super::output::{Output, text};
use super::project::{Of, board_in, put};
use super::show_list;

#[derive(clap::Subcommand)]
pub enum Command {
    /// List the boards, with their columns and how many cards each has
    List {
        /// The archived boards instead
        #[arg(long)]
        archived: bool,
        #[command(flatten)]
        of: Of,
        #[command(flatten)]
        paging: Paging,
    },
    /// Show one, by name or id
    Show {
        board: String,
        #[command(flatten)]
        of: Of,
    },
    /// Create a board. It starts with a column of each kind
    Create {
        name: String,
        #[command(flatten)]
        of: Of,
    },
    /// Rename a board
    Rename {
        board: String,
        name: String,
        #[command(flatten)]
        of: Of,
    },
    /// Move a board to another project, with its cards, whose keys stay
    Move {
        /// By name, or by id if several projects have a board with this name
        board: String,
        /// Where it goes, by slug or id
        #[arg(long)]
        to: String,
        /// What to call it there, if that project has a board with its name
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        of: Of,
    },
    /// Archive a board. Its cards stay readable, and none is ready. Not while an agent holds one
    Archive {
        board: String,
        #[command(flatten)]
        of: Of,
    },
    /// Bring back an archived board
    Unarchive {
        board: String,
        #[command(flatten)]
        of: Of,
    },
    /// Show the prefix of new cards' keys, or set it (admins)
    Prefix {
        prefix: Option<String>,
        #[command(flatten)]
        of: Of,
    },
}

pub fn run(command: Command, client: &Client, output: Output) -> Result<()> {
    let board = match command {
        Command::List {
            archived,
            of,
            paging,
        } => {
            let mut query = Vec::new();
            query.extend(archived.then(|| ("archived", "true".into())));
            query.extend(of.wanted().map(|project| ("project", project)));
            let list = client.list(&["boards"], &query, &paging)?;
            let several = {
                let boards = list["items"].as_array().into_iter().flatten();
                let mut projects = boards.map(|board| text(board, "/project/slug"));
                let first = projects.next();
                projects.any(|project| Some(project) != first)
            };
            show_list(output, &list, "no boards", |board| match several {
                true => format!("{}: {}", text(board, "/project/slug"), describe(board)),
                false => describe(board),
            });
            return Ok(());
        }
        Command::Prefix { prefix, of } => {
            let path = ["card-prefix"];
            let project = of.wanted();
            let prefix = match prefix {
                None => {
                    let query: Vec<_> = project.map(|one| ("project", one)).into_iter().collect();
                    client.ask(Method::GET, &path, &query, None)?
                }
                Some(prefix) => {
                    let mut body = json!({ "prefix": prefix });
                    put(&mut body, project);
                    client.send(Method::PUT, &path, body)?
                }
            };
            output.show(&prefix, |prefix| text(prefix, "/prefix").to_owned());
            return Ok(());
        }
        Command::Show { board, of } => client.fetch(&["boards", &board_in(client, of, board)?])?,
        Command::Create { name, of } => {
            let mut new = json!({ "name": name });
            put(&mut new, of.wanted());
            client.send(Method::POST, &["boards"], new)?
        }
        Command::Move {
            board,
            to,
            name,
            of,
        } => {
            let board = board_in(client, of, board)?;
            let patch = json!({ "project": to, "name": name });
            client.send(Method::PATCH, &["boards", &board], patch)?
        }
        Command::Rename { board, name, of } => {
            let board = board_in(client, of, board)?;
            client.send(Method::PATCH, &["boards", &board], json!({ "name": name }))?
        }
        Command::Archive { board, of } => archive(client, &board_in(client, of, board)?, true)?,
        Command::Unarchive { board, of } => archive(client, &board_in(client, of, board)?, false)?,
    };
    output.show(&board, describe);
    Ok(())
}

fn archive(client: &Client, board: &str, archived: bool) -> Result<Value> {
    let patch = json!({ "archived": archived });
    client.send(Method::PATCH, &["boards", board], patch)
}

fn describe(board: &Value) -> String {
    let archived = match board["archived_at"].is_string() {
        true => " (archived)",
        false => "",
    };
    let columns = board["columns"].as_array().map(Vec::as_slice);
    let columns = columns.unwrap_or_default().iter();
    let columns: String = columns
        .map(|column| format!("\n  {}", describe_column(column)))
        .collect();
    format!("{}{archived}{columns}", text(board, "/name"))
}

fn describe_column(column: &Value) -> String {
    let (name, kind) = (text(column, "/name"), text(column, "/kind"));
    format!("{name} ({kind}, {} cards)", column["cards"])
}

/// Where among the columns.
#[derive(clap::Args)]
#[group(multiple = false)]
pub struct Place {
    /// Before all others
    #[arg(long)]
    first: bool,
    /// After all others
    #[arg(long)]
    last: bool,
    /// Right before this column
    #[arg(long, value_name = "COLUMN")]
    before: Option<String>,
    /// Right after this column
    #[arg(long, value_name = "COLUMN")]
    after: Option<String>,
}

impl Place {
    fn json(self) -> Option<Value> {
        match self {
            Self { first: true, .. } => Some("top".into()),
            Self { last: true, .. } => Some("bottom".into()),
            Self { before, after, .. } => before
                .map(|column| json!({ "before": column }))
                .or(after.map(|column| json!({ "after": column }))),
        }
    }
}

#[derive(clap::Subcommand)]
pub enum ColumnCommand {
    /// Add a column, the last if not told where
    Create {
        name: String,
        /// What being in it means for a card: `todo` waits to be claimed, `doing` is being worked on, or
        /// waits for something, such as a review, and `done` no longer holds back what it blocks. It never
        /// changes
        #[arg(long, value_parser = ["todo", "doing", "done"])]
        kind: String,
        /// The board, by name or id. Only needed when there is more than one
        #[arg(long)]
        board: Option<String>,
        #[command(flatten)]
        of: Of,
        #[command(flatten)]
        place: Place,
    },
    /// Rename a column
    Rename {
        column: String,
        name: String,
        /// The board, by name or id. Only needed when there is more than one
        #[arg(long)]
        board: Option<String>,
        #[command(flatten)]
        of: Of,
    },
    /// Move a column on its board
    Move {
        column: String,
        /// The board, by name or id. Only needed when there is more than one
        #[arg(long)]
        board: Option<String>,
        #[command(flatten)]
        of: Of,
        #[command(flatten)]
        place: Place,
    },
    /// Delete a column. It must be empty, archived cards included, and not the last of its kind
    Delete {
        column: String,
        /// The board, by name or id. Only needed when there is more than one
        #[arg(long)]
        board: Option<String>,
        #[command(flatten)]
        of: Of,
    },
}

pub fn run_column(command: ColumnCommand, client: &Client, output: Output) -> Result<()> {
    let column = match command {
        ColumnCommand::Create {
            name,
            kind,
            board,
            of,
            place,
        } => {
            let board = the_board(client, of, board)?;
            let new = json!({ "name": name, "kind": kind, "place": place.json() });
            client.send(Method::POST, &["boards", &board, "columns"], new)?
        }
        ColumnCommand::Rename {
            column,
            name,
            board,
            of,
        } => {
            let board = the_board(client, of, board)?;
            let path = ["boards", &board, "columns", &column];
            client.send(Method::PATCH, &path, json!({ "name": name }))?
        }
        ColumnCommand::Move {
            column,
            board,
            of,
            place,
        } => {
            let place = place.json().ok_or_else(|| {
                Failure::usage("where to? Give --first, --last, --before or --after")
            })?;
            let board = the_board(client, of, board)?;
            let path = ["boards", &board, "columns", &column];
            client.send(Method::PATCH, &path, json!({ "place": place }))?
        }
        ColumnCommand::Delete { column, board, of } => {
            let board = the_board(client, of, board)?;
            let path = ["boards", &board, "columns", &column];
            let done = client.ask(Method::DELETE, &path, &[], None)?;
            output.show(&done, |_| format!("deleted {column}"));
            return Ok(());
        }
    };
    output.show(&column, describe_column);
    Ok(())
}

/// The one named, or the only one there is.
fn the_board(client: &Client, of: Of, board: Option<String>) -> Result<String> {
    if let Some(board) = board {
        return board_in(client, of, board);
    }
    let query: Vec<_> = of
        .wanted()
        .map(|project| ("project", project))
        .into_iter()
        .collect();
    let list = client.ask(Method::GET, &["boards"], &query, None)?;
    match list["items"].as_array().map(Vec::as_slice) {
        Some([board]) => Ok(text(board, "/id").to_owned()),
        Some([]) | None => Err(Failure::new(NOT_FOUND, "not_found", "there is no board")),
        Some(boards) => {
            let names: Vec<&str> = boards.iter().map(|board| text(board, "/name")).collect();
            Err(Failure::usage(format!(
                "which board? Give --board: {}",
                names.join(", ")
            )))
        }
    }
}
