//! Files on cards and pages: sending them, and having them on disk again.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::failure::{Failure, Result};
use super::http::{Client, Paging};
use super::output::{Output, text, when};
use super::project::Of;
use super::show_list;
use crate::os;

/// The files to attach, for `card attach` and `page attach`.
#[derive(clap::Args)]
pub struct Files {
    /// `-` is stdin, and needs --name
    #[arg(required = true, value_name = "FILE")]
    files: Vec<PathBuf>,
    /// Attach it under this name, instead of its own. For one file
    #[arg(long)]
    name: Option<String>,
}

#[derive(clap::Subcommand)]
pub enum Command {
    /// List attached files, newest first: all of the workspace's, or those of a card or page
    List {
        #[arg(long, conflicts_with = "page")]
        card: Option<String>,
        #[arg(long)]
        page: Option<String>,
        #[command(flatten)]
        of: Of,
        #[command(flatten)]
        paging: Paging,
    },
    /// Download a file, by its id
    ///
    /// It goes to the current folder under its own name, and never over a file that is there. With
    /// --output it goes where you say, whatever is there.
    Get {
        /// As `card show`, `page show` and `attachment list` print it, or as attachment:ID
        id: String,
        /// Where to write it, or `-` for stdout
        #[arg(long, short, value_name = "FILE")]
        output: Option<PathBuf>,
    },
    /// Remove files, by their ids. The server deletes what was in them some weeks later
    Remove {
        #[arg(required = true)]
        ids: Vec<String>,
    },
}

pub fn run(command: Command, client: &Client, output: Output) -> Result<()> {
    match command {
        Command::List {
            card,
            page,
            of,
            paging,
        } => {
            let path = match (&card, &page) {
                (Some(card), _) => vec!["cards", card, "attachments"],
                (None, Some(page)) => vec!["pages", page, "attachments"],
                (None, None) => vec!["attachments"],
            };
            // What a card or a page has is in its project.
            let project = of.wanted().filter(|_| card.is_none() && page.is_none());
            let query: Vec<_> = project.map(|one| ("project", one)).into_iter().collect();
            let list = client.list(&path, &query, &paging)?;
            show_list(output, &list, "no files", |file| {
                let on = [text(file, "/card"), text(file, "/page")].concat();
                let (by, at) = (text(file, "/author/name"), when(file, "/created_at"));
                format!("{}, on {on}, by {by} at {at}", line(file))
            });
            Ok(())
        }
        Command::Get { id, output: to } => get(client, output, strip(&id), to.as_deref()),
        Command::Remove { ids } => {
            for id in &ids {
                let id = strip(id);
                client.ask(ureq::http::Method::DELETE, &["attachments", id], &[], None)?;
                output.show(&json!({ "removed": id }), |_| format!("removed {id}"));
            }
            Ok(())
        }
    }
}

/// An id as a text has it.
fn strip(id: &str) -> &str {
    id.strip_prefix("attachment:").unwrap_or(id)
}

/// `0197… login.png (image/png, 1280x720, 340 KB)`
fn line(file: &Value) -> String {
    let size = match (file["width"].as_i64(), file["height"].as_i64()) {
        (Some(width), Some(height)) => format!(", {width}x{height}"),
        _ => String::new(),
    };
    let marks = file["marks"].as_array().into_iter().flatten();
    let marks: Vec<&str> = marks.filter_map(Value::as_str).collect();
    let mut marks = match marks.is_empty() {
        true => String::new(),
        false => format!(", marked {}", marks.join(" ")),
    };
    if let Some(why) = file["withheld"].as_str() {
        marks += &format!(", withheld: {why}");
    }
    format!(
        "{} {} ({}{size}, {} KB{marks})",
        text(file, "/id"),
        text(file, "/name"),
        text(file, "/type"),
        (file["size"].as_i64().unwrap_or(0) + 1023) / 1024
    )
}

/// The first files of a card or a page, each on a line of its own, for what `show` prints before the text:
/// agents see only the beginning of a long output. `all` is the option that lists the rest.
pub fn lines(owner: &Value, all: &str) -> String {
    const SHOWN: usize = 10;
    let files = owner["attachments"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if files.is_empty() {
        return String::new();
    }
    let first = files.iter().take(SHOWN);
    let mut lines: String = first.map(|file| format!("  {}\n", line(file))).collect();
    if files.len() > SHOWN {
        let more = files.len() - SHOWN;
        lines += &format!("  and {more} more: feedme attachment list {all}\n");
    }
    format!("files:\n{lines}")
}

/// Attaches to `cards/KEY` or `pages/SLUG`. If one of several is refused, those before it stay, and
/// are said.
pub fn attach(client: &Client, output: Output, owner: [&str; 2], files: Files) -> Result<()> {
    let Files { files, name } = files;
    if name.is_some() && files.len() > 1 {
        return Err(Failure::usage("--name is for one file"));
    }
    let mut attached = Vec::new();
    let mut failed = None;
    for file in &files {
        match send(client, owner, file, name.as_deref()) {
            Ok(file) => attached.push(file),
            Err(failure) => {
                failed = Some(failure.in_file(&file.display().to_string()));
                break;
            }
        }
    }
    if !attached.is_empty() {
        output.show(&json!({ "items": attached }), |list| {
            let files = list["items"].as_array().into_iter().flatten();
            let lines = files.map(|file| {
                let mark = if file["width"].is_null() { "" } else { "!" };
                let id = text(file, "/id");
                format!("attached {}\n  {mark}[text](attachment:{id})\n", line(file))
            });
            lines.collect()
        });
    }
    failed.map_or(Ok(()), Err)
}

fn send(
    client: &Client,
    [kind, owner]: [&str; 2],
    file: &Path,
    name: Option<&str>,
) -> Result<Value> {
    let cannot = |error: std::io::Error| Failure::usage(format!("cannot read it: {error}"));
    let (content, size): (Box<dyn Read>, u64) = if file == Path::new("-") {
        if name.is_none() {
            return Err(Failure::usage("stdin has no name: give one with --name"));
        }
        let mut bytes = Vec::new();
        std::io::stdin()
            .lock()
            .read_to_end(&mut bytes)
            .map_err(cannot)?;
        let size = bytes.len() as u64;
        (Box::new(std::io::Cursor::new(bytes)), size)
    } else {
        let file = File::open(file).map_err(cannot)?;
        let about = file.metadata().map_err(cannot)?;
        if !about.is_file() {
            return Err(Failure::usage("it is not a file"));
        }
        (Box::new(file), about.len())
    };
    let own = file.file_name().map(|name| name.to_string_lossy());
    let name = name.or(own.as_deref()).unwrap_or_default().to_owned();
    client.upload(
        &[kind, owner, "attachments"],
        &[("name", name)],
        content,
        size,
    )
}

fn get(client: &Client, output: Output, id: &str, to: Option<&Path>) -> Result<()> {
    let about = client.fetch(&["attachments", id])?;
    let size = about["size"].as_u64().unwrap_or(0);
    let mut content = client.download(&["attachments", id, "content"])?;
    let cut = |error: std::io::Error| Failure::network(format!("the download failed: {error}"));
    if to == Some(Path::new("-")) {
        return match std::io::copy(&mut content, &mut std::io::stdout().lock()) {
            // Whoever was reading has what it wanted.
            Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
            copied => copied.map(drop).map_err(cut),
        };
    }
    // The server cleans names, but it is not up to it where a file goes on this disk.
    let own = text(&about, "/name");
    let (path, mut options) = (to.unwrap_or(Path::new(own)), OpenOptions::new());
    if to.is_some() {
        options.write(true).create(true).truncate(true);
    } else {
        let plain = !own.is_empty()
            && !own.contains(['/', '\\'])
            && !own.contains(char::is_control)
            && os::is_file_name(own);
        if !plain || own.starts_with('.') {
            // A hidden one may be read by programs as their settings.
            return Err(Failure::usage(format!(
                "its name is {own:?}: say where it goes with --output"
            )));
        }
        options.write(true).create_new(true);
    }
    let cannot = |error: std::io::Error| {
        let hint = if to.is_none() && error.kind() == std::io::ErrorKind::AlreadyExists {
            ". Say where with --output"
        } else {
            ""
        };
        Failure::usage(format!("cannot write {}: {error}{hint}", path.display()))
    };
    let mut file = options.open(path).map_err(cannot)?;
    let copied = std::io::copy(&mut content, &mut file).and_then(|copied| {
        file.flush()?;
        Ok(copied)
    });
    let copied = copied.and_then(|copied| match copied == size {
        true => Ok(()),
        false => Err(std::io::Error::other("it ended early")),
    });
    if let Err(error) = copied {
        // Half a file under the name of the whole one is worse than none.
        let _ = std::fs::remove_file(path);
        return Err(cut(error));
    }
    let done = json!({ "path": path.display().to_string(), "attachment": about });
    output.show(&done, |_| format!("{}", path.display()));
    Ok(())
}
