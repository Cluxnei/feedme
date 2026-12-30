//! Canvases and their frames, the live pages that agents publish on them.
//!
//! A frame is code: its body comes from a file or stdin, and goes to one as it is.

use serde_json::{Value, json};
use ureq::http::Method;

use super::failure::{Failure, Result};
use super::http::{Client, Paging};
use super::input::{Body, read_file};
use super::output::{Output, text, when};
use super::page::Saving;
use super::project::{Of, put};
use super::show_list;

#[derive(clap::Subcommand)]
pub enum Command {
    /// List the canvases, the latest made first
    List {
        /// The archived canvases instead
        #[arg(long)]
        archived: bool,
        #[command(flatten)]
        of: Of,
        #[command(flatten)]
        paging: Paging,
    },
    /// Show one, by slug or id. `frame list` has its frames
    Show { canvas: String },
    /// Create a canvas
    Create {
        name: String,
        /// Its name in addresses and commands [default: made from the name]
        #[arg(long)]
        slug: Option<String>,
        #[command(flatten)]
        of: Of,
    },
    /// Change a canvas's name, its slug, or both. The old slug stops working
    Rename {
        canvas: String,
        #[arg(required_unless_present = "slug")]
        name: Option<String>,
        #[arg(long)]
        slug: Option<String>,
    },
    /// Archive a canvas, with its frames
    Archive { canvas: String },
    /// Bring back an archived canvas, with the frames that were on it
    Unarchive { canvas: String },
}

pub fn run(command: Command, client: &Client, output: Output) -> Result<()> {
    let change =
        |canvas: &str, patch: Value| client.send(Method::PATCH, &["canvases", canvas], patch);
    let canvas = match command {
        Command::List {
            archived,
            of,
            paging,
        } => {
            let mut query = Vec::new();
            query.extend(archived.then(|| ("archived", "true".into())));
            query.extend(of.wanted().map(|project| ("project", project)));
            let list = client.list(&["canvases"], &query, &paging)?;
            show_list(output, &list, "no canvases", describe);
            return Ok(());
        }
        Command::Show { canvas } => client.fetch(&["canvases", &canvas])?,
        Command::Create { name, slug, of } => {
            let mut new = json!({ "name": name, "slug": slug });
            put(&mut new, of.wanted());
            client.send(Method::POST, &["canvases"], new)?
        }
        Command::Rename { canvas, name, slug } => {
            change(&canvas, json!({ "name": name, "slug": slug }))?
        }
        Command::Archive { canvas } => change(&canvas, json!({ "archived": true }))?,
        Command::Unarchive { canvas } => change(&canvas, json!({ "archived": false }))?,
    };
    output.show(&canvas, describe);
    Ok(())
}

/// ` (archived)`, of anything that can be.
fn archived(one: &Value) -> &'static str {
    match one["archived_at"].is_string() {
        true => " (archived)",
        false => "",
    }
}

/// `onboarding: Onboarding, 4 frames, 2 open comments`
fn describe(canvas: &Value) -> String {
    format!(
        "{}: {}{}, {} frames, {} open comments",
        text(canvas, "/slug"),
        text(canvas, "/name"),
        archived(canvas),
        canvas["frames"],
        canvas["open_comments"]
    )
}

// ---- Frames ----

/// Where a frame is, in CSS pixels.
#[derive(clap::Args)]
pub struct Area {
    /// Of its left edge. Goes with --y
    #[arg(long, value_name = "N", allow_hyphen_values = true)]
    x: Option<i64>,
    /// Of its top edge. Goes with --x
    #[arg(long, value_name = "N", allow_hyphen_values = true)]
    y: Option<i64>,
    #[arg(long, value_name = "N")]
    width: Option<i64>,
    #[arg(long, value_name = "N")]
    height: Option<i64>,
}

#[derive(Clone, Copy, PartialEq, clap::ValueEnum)]
pub enum Kind {
    Html,
    Svg,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum State {
    Open,
    Resolved,
    All,
}

#[derive(clap::Subcommand)]
pub enum FrameCommand {
    /// List the frames of a canvas, with their ids
    List {
        canvas: String,
        /// The archived frames instead
        #[arg(long)]
        archived: bool,
        #[command(flatten)]
        paging: Paging,
    },
    /// Show what a frame is, or its code with --body
    Show {
        frame: String,
        /// Print the code alone, for a file, and the version on stderr
        #[arg(long)]
        body: bool,
        /// The code as it was in this version
        #[arg(long, value_name = "N", requires = "body")]
        at: Option<i64>,
    },
    /// Publish a new frame on a canvas
    ///
    /// It is one HTML document, or an SVG image, of up to 1 MB. It runs without network, session or storage: CSS,
    /// JavaScript and images (as data: URIs) all go in it.
    Create {
        canvas: String,
        title: String,
        /// The file with its code, or `-` for stdin
        #[arg(value_name = "FILE")]
        source: String,
        /// [default: svg for a file that ends in .svg, or else html]
        #[arg(long)]
        kind: Option<Kind>,
        /// Without --x and --y it goes beside the others
        #[command(flatten)]
        area: Area,
        /// What it is for, for the frame's history
        #[arg(long)]
        summary: Option<String>,
        /// Link it to this card, such as the one it is about
        #[arg(long)]
        card: Option<String>,
    },
    /// Publish a new version of a frame. Needs --base-version, the version you read
    Publish {
        frame: String,
        /// The file with its code, or `-` for stdin
        #[arg(value_name = "FILE")]
        source: String,
        #[command(flatten)]
        saving: Saving,
    },
    /// Change a frame's title
    Rename { frame: String, title: String },
    /// Move a frame, change its size, or both
    Move {
        frame: String,
        #[command(flatten)]
        area: Area,
    },
    /// Archive a frame
    Archive { frame: String },
    /// Bring back an archived frame
    Unarchive { frame: String },
    /// Link a frame to a card
    Link { frame: String, card: String },
    /// Remove such a link
    Unlink { frame: String, card: String },
    /// List a frame's versions, newest first
    Versions {
        frame: String,
        #[command(flatten)]
        paging: Paging,
    },
    /// Publish an old version again, as a new one. Needs --base-version
    Restore {
        frame: String,
        /// The version to bring back
        version: i64,
        #[command(flatten)]
        saving: Saving,
    },
    /// List what was said on a frame, oldest first
    Comments {
        frame: String,
        #[arg(long, default_value = "open")]
        state: State,
        #[command(flatten)]
        paging: Paging,
    },
    /// Comment on a frame, or answer a comment there
    Comment {
        frame: String,
        #[command(flatten)]
        body: Body,
        /// Point at a place: how far from the left, from 0 to 1. Goes with --y
        #[arg(long, requires = "y")]
        x: Option<f64>,
        /// And how far from the top
        #[arg(long, requires = "x")]
        y: Option<f64>,
        /// The version it is about [default: the current one]
        #[arg(long, value_name = "N")]
        at: Option<i64>,
        /// Answer the comment with this id
        #[arg(long, value_name = "COMMENT", conflicts_with_all = ["x", "y", "edit"])]
        reply_to: Option<String>,
        /// And resolve it
        #[arg(long, requires = "reply_to")]
        resolve: bool,
        /// Correct a comment of yours instead, by its id
        #[arg(long, value_name = "COMMENT", conflicts_with_all = ["x", "y", "at"])]
        edit: Option<String>,
    },
    /// Resolve a comment: what it asks for was dealt with
    Resolve { frame: String, comment: String },
    /// Open a resolved comment again
    Reopen { frame: String, comment: String },
}

pub fn run_frame(command: FrameCommand, client: &Client, output: Output) -> Result<()> {
    let change = |frame: &str, patch: Value| client.send(Method::PATCH, &["frames", frame], patch);
    let frame = match command {
        FrameCommand::List {
            canvas,
            archived,
            paging,
        } => {
            let query = archived.then(|| ("archived", "true".to_owned()));
            let query: Vec<_> = query.into_iter().collect();
            let list = client.list(&["canvases", &canvas, "frames"], &query, &paging)?;
            show_list(output, &list, "no frames", line);
            return Ok(());
        }
        FrameCommand::Show { frame, body, at } => return show(client, output, &frame, body, at),
        FrameCommand::Create {
            canvas,
            title,
            source,
            kind,
            area,
            summary,
            card,
        } => {
            let is_svg = source.to_ascii_lowercase().ends_with(".svg");
            let kind = kind.unwrap_or(if is_svg { Kind::Svg } else { Kind::Html });
            let mut new = area.json();
            new["title"] = title.into();
            new["kind"] = if kind == Kind::Svg { "svg" } else { "html" }.into();
            new["body"] = read_file(&source)?.into();
            new["summary"] = summary.into();
            new["card"] = card.clone().into();
            let frame = client.send(Method::POST, &["canvases", &canvas, "frames"], new)?;
            if let Some(card) = &card {
                output.note(&format!("linked to {card}"));
            }
            frame
        }
        FrameCommand::Publish {
            frame,
            source,
            saving,
        } => {
            let (base, summary) = base(saving, &frame)?;
            let body = read_file(&source)?;
            let new = json!({ "base_version": base, "body": body, "summary": summary });
            let published = client.send(Method::POST, &["frames", &frame, "versions"], new);
            published.map_err(|failure| explain(failure, &frame))?
        }
        FrameCommand::Restore {
            frame,
            version,
            saving,
        } => {
            let (base, summary) = base(saving, &frame)?;
            let how = json!({ "base_version": base, "summary": summary });
            let path = [
                "frames",
                &frame,
                "versions",
                &version.to_string(),
                "restore",
            ];
            let restored = client.send(Method::POST, &path, how);
            restored.map_err(|failure| explain(failure, &frame))?
        }
        FrameCommand::Rename { frame, title } => change(&frame, json!({ "title": title }))?,
        FrameCommand::Move { frame, area } => {
            let to = area.json();
            if to.as_object().is_none_or(serde_json::Map::is_empty) {
                return Err(Failure::usage(
                    "where to? Give --x, --y, --width, --height, or some of them",
                ));
            }
            change(&frame, to)?
        }
        FrameCommand::Archive { frame } => change(&frame, json!({ "archived": true }))?,
        FrameCommand::Unarchive { frame } => change(&frame, json!({ "archived": false }))?,
        FrameCommand::Link { frame, card } => {
            let path = ["cards", &card, "frames", &frame];
            let card = client.ask(Method::PUT, &path, &[], None)?;
            output.show(&card, |card| {
                format!("linked {frame} to {}", text(card, "/key"))
            });
            return Ok(());
        }
        FrameCommand::Unlink { frame, card } => {
            let path = ["cards", &card, "frames", &frame];
            let card = client.ask(Method::DELETE, &path, &[], None)?;
            output.show(&card, |card| {
                format!("unlinked {frame} from {}", text(card, "/key"))
            });
            return Ok(());
        }
        FrameCommand::Versions { frame, paging } => {
            let list = client.list(&["frames", &frame, "versions"], &[], &paging)?;
            show_list(output, &list, "no versions", |version| {
                let restored = match version["restored_from"].as_i64() {
                    Some(from) => format!(" (version {from} again)"),
                    None => String::new(),
                };
                let summary = match text(version, "/summary") {
                    "" => String::new(),
                    summary => format!(": {summary}"),
                };
                format!(
                    "{} {} {}, {} bytes{restored}{summary}",
                    version["version"],
                    when(version, "/created_at"),
                    text(version, "/author/name"),
                    version["size"],
                )
            });
            return Ok(());
        }
        FrameCommand::Comments {
            frame,
            state,
            paging,
        } => {
            let state = match state {
                State::Open => Some(("state", "open".to_owned())),
                State::Resolved => Some(("state", "resolved".to_owned())),
                State::All => None,
            };
            let query: Vec<_> = state.into_iter().collect();
            let list = client.list(&["frames", &frame, "comments"], &query, &paging)?;
            show_list(output, &list, "no comments", describe_thread);
            return Ok(());
        }
        FrameCommand::Comment {
            frame,
            body,
            x,
            y,
            at,
            reply_to,
            resolve,
            edit,
        } => {
            let body = body.required()?;
            let path = ["frames", &frame, "comments"];
            let thread = match &edit {
                Some(id) => {
                    let path = [&path[..], &[id]].concat();
                    client.send(Method::PATCH, &path, json!({ "body": body }))?
                }
                None => {
                    let new = json!({
                        "body": body, "x": x, "y": y, "version": at, "reply_to": reply_to, "resolve": resolve,
                    });
                    client.send(Method::POST, &path, new)?
                }
            };
            output.show(&thread, describe_thread);
            return Ok(());
        }
        FrameCommand::Resolve { frame, comment } => {
            return resolve(client, output, &frame, &comment, true);
        }
        FrameCommand::Reopen { frame, comment } => {
            return resolve(client, output, &frame, &comment, false);
        }
    };
    output.show(&frame, line);
    Ok(())
}

impl Area {
    /// Only what was given.
    fn json(&self) -> Value {
        let mut area = json!({});
        for (name, value) in [
            ("x", self.x),
            ("y", self.y),
            ("width", self.width),
            ("height", self.height),
        ] {
            if let Some(value) = value {
                area[name] = value.into();
            }
        }
        area
    }
}

/// The version that was read, which a new one cannot do without: it replaces the whole of it.
fn base(saving: Saving, frame: &str) -> Result<(i64, Option<String>)> {
    let Saving {
        base_version,
        summary,
    } = saving;
    let base = base_version.ok_or_else(|| {
        Failure::usage(format!(
            "this replaces the whole frame: say which version you read with --base-version N, so that nobody \
             else's change is lost. `feedme frame show {frame}` prints it"
        ))
    })?;
    Ok((base, summary))
}

fn explain(failure: Failure, frame: &str) -> Failure {
    match failure.is_stale() {
        true => failure.hint(&format!(
            "`feedme frame show {frame} --body` prints what it has now: take it in, and publish again on that version"
        )),
        false => failure,
    }
}

fn show(client: &Client, output: Output, frame: &str, body: bool, at: Option<i64>) -> Result<()> {
    if !body {
        let found = client.fetch(&["frames", frame])?;
        output.show(&found, |found| {
            let cards = found["cards"].as_array().into_iter().flatten();
            let cards: Vec<&str> = cards.map(|card| text(card, "/key")).collect();
            let mut said = line(found);
            said += &format!(
                "\non {}, version {} by {} at {}",
                text(found, "/canvas/slug"),
                found["version"],
                text(found, "/updated_by/name"),
                when(found, "/updated_at")
            );
            if !cards.is_empty() {
                said += &format!("\ncards: {}", cards.join(", "));
            }
            said
        });
        return Ok(());
    }
    let found = match at {
        Some(version) => client.fetch(&["frames", frame, "versions", &version.to_string()])?,
        None => {
            let full = [("view", "full".to_owned())];
            client.ask(Method::GET, &["frames", frame], &full, None)?
        }
    };
    if output.json {
        output.show(&found, |_| String::new());
        return Ok(());
    }
    // As it is, with no line break of ours, so that publishing it again changes nothing.
    output.write(text(&found, "/body"));
    if at.is_none() {
        output.note(&format!("version {}", found["version"]));
    }
    Ok(())
}

fn resolve(
    client: &Client,
    output: Output,
    frame: &str,
    comment: &str,
    resolved: bool,
) -> Result<()> {
    let path = ["frames", frame, "comments", comment];
    let thread = client.send(Method::PATCH, &path, json!({ "resolved": resolved }))?;
    output.show(&thread, |thread| {
        let said = if resolved { "resolved" } else { "open again" };
        format!("{said}: {}", text(thread, "/id"))
    });
    Ok(())
}

/// `0197…: Login, html, version 3, 5120 bytes, 1280x800 at 0,0, 1 open comments`
fn line(frame: &Value) -> String {
    format!(
        "{}: {}{}, {}, version {}, {} bytes, {}x{} at {},{}, {} open comments",
        text(frame, "/id"),
        text(frame, "/title"),
        archived(frame),
        text(frame, "/kind"),
        frame["version"],
        frame["size"],
        frame["width"],
        frame["height"],
        frame["x"],
        frame["y"],
        frame["open_comments"]
    )
}

fn describe_thread(thread: &Value) -> String {
    let said = |comment: &Value, indent: &str| {
        let edited = match comment["edited_at"].is_string() {
            true => ", edited",
            false => "",
        };
        let mut said = format!(
            "{} {}{edited} ({})",
            text(comment, "/author/name"),
            when(comment, "/created_at"),
            text(comment, "/id"),
        );
        let lines = text(comment, "/body").trim_end().lines();
        for line in lines {
            said += &format!("\n{indent}{line}");
        }
        said
    };
    let mut place = format!(
        "comment {}, version {}",
        thread["number"], thread["version"]
    );
    if let (Some(x), Some(y)) = (thread["x"].as_f64(), thread["y"].as_f64()) {
        place += &format!(", at {x:.3},{y:.3}");
    }
    if let Some(by) = thread["resolved_by"]["name"].as_str() {
        place += &format!(", resolved by {by}");
    }
    let mut all = format!("{place}\n{}", said(thread, "  "));
    for reply in thread["replies"].as_array().into_iter().flatten() {
        all += &format!("\n  - {}", said(reply, "    "));
    }
    all + "\n"
}
