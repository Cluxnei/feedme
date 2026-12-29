//! The event log and the search.

use serde_json::Value;

use super::failure::{Failure, NOT_FOUND, Result};
use super::http::{Client, Follow, Paging};
use super::output::{Output, text, when};
use super::project::Of;
use super::show_list;

#[derive(clap::Args)]
pub struct Search {
    #[arg(required = true)]
    words: Vec<String>,
    /// Only these: card, page, frame, agent…
    #[arg(long)]
    kind: Option<String>,
    #[command(flatten)]
    of: Of,
    #[command(flatten)]
    paging: Paging,
}

pub fn search(args: Search, client: &Client, output: Output) -> Result<()> {
    let mut query = vec![("q", args.words.join(" "))];
    query.extend(args.kind.map(|kind| ("kind", kind)));
    query.extend(args.of.wanted().map(|project| ("project", project)));
    let hits = client.list(&["search"], &query, &args.paging)?;
    show_list(output, &hits, "nothing found", |hit| {
        // A card's title starts with its key. A server from before 1.2.0 sends no slug: any page command
        // takes the id too.
        let id = match (text(hit, "/kind"), hit["slug"].as_str()) {
            ("card", _) => String::new(),
            (_, Some(slug)) => format!(" ({slug})"),
            _ => format!(" ({})", text(hit, "/id")),
        };
        let snippet = text(hit, "/snippet").split_whitespace();
        let snippet = snippet.collect::<Vec<_>>().join(" ");
        let gap = if snippet.is_empty() { "" } else { "\n    " };
        let (kind, title) = (text(hit, "/kind"), text(hit, "/title"));
        format!("{kind}: {title}{id}{gap}{snippet}")
    });
    Ok(())
}

#[derive(clap::Args)]
pub struct Activity {
    /// Only what happened to this card
    #[arg(long, value_name = "KEY", conflicts_with_all = ["page", "frame", "kind"])]
    card: Option<String>,
    /// Only what happened to this page
    #[arg(long, value_name = "SLUG", conflicts_with_all = ["frame", "kind"])]
    page: Option<String>,
    /// Only what happened to this frame of a canvas
    #[arg(long, value_name = "ID", conflicts_with = "kind")]
    frame: Option<String>,
    /// Only what happened to a kind of thing: card, page, canvas, frame, board, column, agent…
    #[arg(long)]
    kind: Option<String>,
    /// Only what this agent did, by name or id, or this person, by username or id
    #[arg(long)]
    actor: Option<String>,
    #[command(flatten)]
    of: Of,
    /// Go on printing events as they happen, oldest first, until interrupted. Survives a lost
    /// connection without skipping or repeating any. With --json, one event per line
    #[arg(long, conflicts_with_all = ["limit", "cursor", "all"])]
    follow: bool,
    /// Start after the event with this id, 0 for the first of all [default: now]
    #[arg(long, value_name = "ID", requires = "follow", value_parser = clap::value_parser!(i64).range(0..))]
    since: Option<i64>,
    #[command(flatten)]
    paging: Paging,
}

pub fn run(args: Activity, client: &Client, output: Output) -> Result<()> {
    let subject = match (&args.card, &args.page, &args.frame) {
        (Some(card), ..) => Some(client.fetch(&["cards", card])?),
        (.., Some(frame)) => Some(client.fetch(&["frames", frame])?),
        (_, Some(page), _) => Some(client.ask(
            ureq::http::Method::GET,
            &["pages", page],
            &[("view", "outline".into())],
            None,
        )?),
        _ => None,
    };
    let subject = subject.map(|subject| text(&subject, "/id").to_owned());
    let actor = match args.actor {
        None => None,
        // The log knows them by id.
        Some(actor) => Some(match client.fetch(&["agents", &actor]) {
            Ok(agent) => text(&agent, "/id").to_owned(),
            // The id of a person, who may have left since.
            Err(failure) if failure.exit == NOT_FOUND && actor.len() == 36 => actor,
            Err(failure) if failure.exit == NOT_FOUND => {
                let member = client.fetch(&["members", &actor]);
                let missing = "no agent or person here has this name";
                let member = member.map_err(|error| match error.exit {
                    NOT_FOUND => Failure::new(NOT_FOUND, "not_found", missing),
                    _ => error,
                })?;
                text(&member, "/user_id").to_owned()
            }
            Err(failure) => return Err(failure),
        }),
    };

    // A card, a page or a frame is in the project that it is in.
    let project = match &subject {
        Some(_) => args.of.given(),
        None => args.of.wanted(),
    };
    if !args.follow {
        let mut query = Vec::new();
        query.extend(subject.map(|id| ("subject_id", id)));
        query.extend(args.kind.map(|kind| ("subject_type", kind)));
        query.extend(actor.map(|actor| ("actor", actor)));
        query.extend(project.map(|project| ("project", project)));
        let list = client.list(&["events"], &query, &args.paging)?;
        show_list(output, &list, "nothing yet", line);
        return Ok(());
    }

    // Events say it by id, and go on being of it if it is renamed.
    let project = match project {
        None => None,
        Some(project) => {
            let project = client.fetch(&["projects", &project])?;
            Some(text(&project, "/id").to_owned())
        }
    };
    // Asked for even if not needed: a server that was never there is an error, not a lost connection.
    let latest = client.latest_event()?;
    let since = args.since.unwrap_or(latest);
    let is = |wanted: &Option<String>, found: &str| {
        wanted.as_deref().is_none_or(|wanted| wanted == found)
    };
    let mut events = Follow::new(client, output, since);
    loop {
        let event: Result<Value, Failure> = events.next();
        let event = event?;
        if is(&subject, text(&event, "/subject/id"))
            && is(&args.kind, text(&event, "/subject/type"))
            && is(&actor, text(&event, "/actor/id"))
            && is(&project, text(&event, "/project/id"))
            // Where a frame was put is for who shows the canvas: the list leaves it out, too.
            && text(&event, "/verb") != "placed"
        {
            output.show(&event, line);
        }
    }
}

/// `41 2026-12-22T14:03:00Z codex-api moved card FM-12 "Limit login attempts": A fazer -> Feito`
fn line(event: &Value) -> String {
    let payload = &event["payload"];
    let mut line = format!(
        "{} {} {} {} {}",
        event["id"],
        when(event, "/created_at"),
        Some(text(event, "/actor/name"))
            .filter(|name| !name.is_empty())
            .unwrap_or("system"),
        text(event, "/verb"),
        text(event, "/subject/type"),
    );
    if let Some(key) = payload["key"].as_str() {
        line += &format!(" {key}");
    }
    let title = payload["title"].as_str().or(payload["name"].as_str());
    if let Some(title) = title {
        line += &format!(" \"{title}\"");
    }
    let changed = payload["changes"].as_object();
    if let (Some(from), Some(to)) = (payload["from"].as_str(), payload["to"].as_str()) {
        line += &format!(": {from} -> {to}");
    } else if let Some(changes) = changed {
        let fields: Vec<&str> = changes.keys().map(String::as_str).collect();
        line += &format!(": {}", fields.join(", "));
    }
    line
}

#[derive(clap::Args)]
pub struct Report {
    #[arg(value_parser = ["card", "comment", "page", "file", "workspace"])]
    what: String,
    /// A card's key, a comment's or a file's id, or a page's slug. Nothing for the workspace
    id: Option<String>,
    /// What is wrong with it
    #[arg(long)]
    reason: String,
}

pub fn report(args: Report, client: &Client, output: Output) -> Result<()> {
    let mut new = serde_json::json!({ "type": args.what, "reason": args.reason });
    if let Some(id) = args.id {
        new["id"] = id.into();
    }
    let receipt = client.send(ureq::http::Method::POST, &["reports"], new)?;
    output.show(&receipt, |receipt| {
        format!(
            "reported, with the reference {}",
            text(receipt, "/reference")
        )
    });
    Ok(())
}
