//! Cards, and claiming them.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use ureq::http::Method;

use super::failure::{Failure, NETWORK, Result};
use super::http::{Client, Follow, Paging, backoff};
use super::input::{Body, duration, labels, lease};
use super::output::{Output, text, when, words};
use super::page::ATTEMPTS;
use super::project::{Of, put};
use super::{attachment, show_list, work};
use crate::os::Stop;

const PRIORITIES: [&str; 5] = ["none", "low", "medium", "high", "urgent"];

#[derive(clap::Subcommand)]
pub enum Command {
    /// List cards by board, column and position. A card is named by its key, like FM-12
    List(Box<Filter>),
    /// Read a card
    Show { card: String },
    /// Create a card
    Create(Box<New>),
    /// Change a card's title, text, labels, priority or assignee
    ///
    /// A new text replaces the whole of the old one, so it needs --base-version, the version you
    /// read, which `card show` prints. The other fields do without, and say what they replaced.
    Edit(Box<Edit>),
    /// Move a card to another column, or within its own
    Move {
        card: String,
        /// A column of its board, or of --board, by name or id. Leave it out to reorder the card
        column: Option<String>,
        /// To this board, by name or id: to its first column of the same kind, if no column is given
        #[arg(long)]
        board: Option<String>,
        /// To this project, by slug or id: to its first board, or to --board of it
        #[arg(long)]
        project: Option<String>,
        #[command(flatten)]
        place: Place,
    },
    /// List a card's comments, newest first
    Comments {
        card: String,
        #[command(flatten)]
        paging: Paging,
    },
    /// List the cards, pages and frames whose texts mention a card, the latest made first
    Mentions {
        card: String,
        #[command(flatten)]
        paging: Paging,
    },
    /// Comment on a card, in markdown
    Comment {
        card: String,
        #[command(flatten)]
        body: Body,
        /// Replace this comment of yours instead of adding one
        #[arg(long, value_name = "COMMENT_ID")]
        edit: Option<String>,
    },
    /// Attach files to a card: screenshots, logs
    Attach {
        card: String,
        #[command(flatten)]
        files: attachment::Files,
    },
    /// Make a card wait for another
    Block {
        card: String,
        /// The one that has to be done first
        #[arg(long, value_name = "CARD")]
        by: String,
    },
    /// Stop a card from waiting for another
    Unblock {
        card: String,
        /// The one it was waiting for
        #[arg(long, value_name = "CARD")]
        by: String,
    },
    /// Link a page to a card: its report, its specification
    Link {
        card: String,
        #[arg(long)]
        page: String,
    },
    /// Remove a page's link to a card. Neither is changed otherwise
    Unlink {
        card: String,
        #[arg(long)]
        page: String,
    },
    /// Take a card to work on, so that nobody else does, and print it
    ///
    /// The claim ends by itself 15 minutes (or --lease) after the last `card heartbeat`. Claiming a
    /// card moves it from a `todo` column to a `doing` one. If nothing is ready, exits with 5.
    Claim(ClaimArgs),
    /// Renew your claim on a card, for as long again
    Heartbeat {
        card: String,
        /// From now: 15m, 2h, or seconds. From 1m to 4h [default: as when it was claimed]
        #[arg(long, value_parser = lease)]
        lease: Option<Duration>,
    },
    /// Give up a claim, and leave the card where it is for anyone to take
    Release { card: String },
    /// Finish a card you hold: ends the claim and moves it to the `done` column
    Done { card: String },
    /// Put a card away. Nothing is ever deleted
    Archive { card: String },
    /// Bring back an archived card
    Unarchive { card: String },
    /// Hold a claim for as long as a command runs
    ///
    /// Claims the card, or renews your claim on it, then runs the command with the card's key in
    /// FEEDME_CARD, renewing the claim until it ends. If the command fails or this is interrupted,
    /// the claim is released. If it succeeds the claim stays yours, for `card done`, or --done does
    /// that. If the claim is lost, the command is stopped, and this exits with 4.
    ///
    /// Ends with the command's exit code: 126 if it cannot be run, 127 if there is no such command,
    /// 128 and the signal's number if a signal ended it.
    #[command(after_help = "Example: feedme card work FM-12 --done -- make test")]
    Work(work::Args),
}

#[derive(clap::Args)]
pub struct Filter {
    #[command(flatten)]
    of: Of,
    /// Only this board, by name or id
    #[arg(long)]
    board: Option<String>,
    /// Only this column, by name or id
    #[arg(long)]
    column: Option<String>,
    /// Only columns of this kind
    #[arg(long, value_parser = ["todo", "doing", "done"])]
    kind: Option<String>,
    #[arg(long)]
    label: Option<String>,
    /// Only cards assigned to this agent or person
    #[arg(long)]
    assignee: Option<String>,
    /// Only cards that can be worked on: not done, and waiting for no other
    #[arg(long)]
    ready: bool,
    /// Only cards that an agent holds now
    #[arg(long, conflicts_with = "unclaimed")]
    claimed: bool,
    /// Only cards that no agent holds now
    #[arg(long)]
    unclaimed: bool,
    /// Only cards with all of these words, comments included
    #[arg(long, value_name = "WORDS")]
    search: Option<String>,
    /// The archived cards instead
    #[arg(long)]
    archived: bool,
    /// With --json, whole cards, as `card show` has them
    #[arg(long)]
    full: bool,
    #[command(flatten)]
    paging: Paging,
}

/// Where in the column.
#[derive(clap::Args)]
#[group(multiple = false)]
pub struct Place {
    /// Above all others
    #[arg(long)]
    top: bool,
    /// Below all others
    #[arg(long)]
    bottom: bool,
    /// Right above this card
    #[arg(long, value_name = "CARD")]
    before: Option<String>,
    /// Right below this card
    #[arg(long, value_name = "CARD")]
    after: Option<String>,
}

impl Place {
    fn json(self) -> Option<Value> {
        match self {
            Self { top: true, .. } => Some("top".into()),
            Self { bottom: true, .. } => Some("bottom".into()),
            Self { before, after, .. } => before
                .map(|card| json!({ "before": card }))
                .or(after.map(|card| json!({ "after": card }))),
        }
    }
}

#[derive(clap::Args)]
pub struct New {
    title: String,
    #[command(flatten)]
    body: Body,
    /// Separated by commas
    #[arg(long, value_delimiter = ',')]
    labels: Vec<String>,
    #[arg(long, value_parser = PRIORITIES)]
    priority: Option<String>,
    /// An agent or a person, by name or id. Only they will be given it by `claim --next`
    #[arg(long)]
    assignee: Option<String>,
    #[command(flatten)]
    of: Of,
    /// By name or id [default: the project's first board]
    #[arg(long)]
    board: Option<String>,
    /// By name or id [default: the board's first `todo` column]
    #[arg(long)]
    column: Option<String>,
    /// Cards that have to be done first, separated by commas
    #[arg(long, value_name = "CARDS", value_delimiter = ',')]
    blocked_by: Vec<String>,
    #[command(flatten)]
    place: Place,
}

#[derive(clap::Args)]
pub struct Edit {
    card: String,
    #[arg(long)]
    title: Option<String>,
    #[command(flatten)]
    body: Body,
    /// All its labels, separated by commas, replacing the ones it has. '' clears them
    #[arg(long, value_delimiter = ',', conflicts_with_all = ["add_labels", "remove_labels"])]
    labels: Option<Vec<String>>,
    /// Labels to add, separated by commas
    #[arg(long, value_name = "LABELS", value_delimiter = ',')]
    add_labels: Vec<String>,
    /// Labels to take off, separated by commas
    #[arg(long, value_name = "LABELS", value_delimiter = ',')]
    remove_labels: Vec<String>,
    #[arg(long, value_parser = PRIORITIES)]
    priority: Option<String>,
    /// An agent or a person, by name or id
    #[arg(long, conflicts_with = "unassign")]
    assignee: Option<String>,
    /// Assign it to nobody
    #[arg(long)]
    unassign: bool,
    /// The version you read. The edit is refused if the card has changed since
    #[arg(long, value_name = "N")]
    base_version: Option<i64>,
}

#[derive(clap::Args)]
#[command(group(clap::ArgGroup::new("which").required(true).args(["card", "next"])))]
pub struct ClaimArgs {
    /// This card
    card: Option<String>,
    /// The next card that is ready: by priority, started ones first, then by position
    #[arg(long)]
    next: bool,
    /// Only a card with this label
    #[arg(long, requires = "next", conflicts_with = "card")]
    label: Option<String>,
    #[command(flatten)]
    of: Of,
    /// Only a card of this board
    #[arg(long, requires = "next", conflicts_with = "card")]
    board: Option<String>,
    /// If none is ready, wait until one is
    #[arg(long, requires = "next", conflicts_with = "card")]
    pub wait: bool,
    /// Give up waiting after this long, with exit code 5: 90s, 10m, 1h
    #[arg(long, requires = "wait", value_parser = duration)]
    timeout: Option<Duration>,
    /// How long the claim lasts without a renewal, from 1m to 4h [default: 15m]
    #[arg(long, value_parser = lease)]
    lease: Option<Duration>,
}

pub fn run(command: Command, client: Client, output: Output) -> Result<()> {
    let client = Arc::new(client);
    let card = match command {
        Command::List(filter) => return list(&client, output, *filter),
        Command::Comments { card, paging } => {
            let list = client.list(&["cards", &card, "comments"], &[], &paging)?;
            show_list(output, &list, "no comments", describe_comment);
            return Ok(());
        }
        Command::Mentions { card, paging } => {
            let list = client.list(&["cards", &card, "mentions"], &[], &paging)?;
            show_list(output, &list, "not mentioned", |mention| {
                format!("{}: {}", place_of(mention), text(mention, "/title"))
            });
            return Ok(());
        }
        Command::Comment { card, body, edit } => {
            let body = json!({ "body": body.required()? });
            let path = ["cards", &card, "comments"];
            let comment = match &edit {
                None => client.send(Method::POST, &path, body)?,
                Some(id) => client.send(Method::PATCH, &[&path[..], &[id]].concat(), body)?,
            };
            output.show(&comment, |comment| {
                format!("commented on {card} ({})", text(comment, "/id"))
            });
            return Ok(());
        }
        Command::Heartbeat { card, lease } => {
            let claim = heartbeat(&client, &card, lease)?;
            output.show(&claim, |claim| {
                format!("{card} is yours until {}", when(claim, "/expires_at"))
            });
            return Ok(());
        }
        Command::Attach { card, files } => {
            return attachment::attach(&client, output, ["cards", &card], files);
        }
        Command::Work(args) => return work::run(args, &client, output),
        Command::Show { card } => {
            let card = client.fetch(&["cards", &card])?;
            output.show(&card, describe);
            return Ok(());
        }
        Command::Claim(args) => {
            let claimed = claim(&client, output, &args, &channel())?;
            output.show(&json!({ "card": claimed }), |claimed| {
                describe(&claimed["card"])
            });
            return Ok(());
        }
        Command::Edit(args) => return edit(&client, output, *args),
        Command::Create(new) => {
            let new = *new;
            let mut card = json!({
                "title": new.title,
                "description": new.body.read()?.unwrap_or_default(),
                "labels": labels(new.labels),
                "assignee": new.assignee,
                "board": new.board.clone(),
                "column": new.column.clone(),
                "blocked_by": labels(new.blocked_by),
                "place": new.place.json(),
            });
            if let Some(priority) = new.priority {
                card["priority"] = priority.into();
            }
            put(&mut card, new.of.wanted_with(&[&new.board, &new.column]));
            client.send(Method::POST, &["cards"], card)?
        }
        Command::Move {
            card,
            column,
            board,
            project,
            place,
        } => {
            let place = place.json();
            if column.is_none() && board.is_none() && project.is_none() && place.is_none() {
                return Err(Failure::usage(
                    "where to? Give a column, --board or --project, or --top, --bottom, --before or --after",
                ));
            }
            let mut patch = json!({ "column": column, "place": place });
            if let Some(board) = board {
                patch["board"] = board.into();
            }
            put(&mut patch, project);
            client.send(Method::PATCH, &["cards", &card], patch)?
        }
        Command::Block { card, by } => {
            client.ask(Method::PUT, &["cards", &card, "blockers", &by], &[], None)?
        }
        Command::Unblock { card, by } => client.ask(
            Method::DELETE,
            &["cards", &card, "blockers", &by],
            &[],
            None,
        )?,
        Command::Link { card, page } => return link(&client, output, Method::PUT, &card, &page),
        Command::Unlink { card, page } => {
            return link(&client, output, Method::DELETE, &card, &page);
        }
        Command::Release { card } => act(&client, &card, "release")?,
        Command::Done { card } => act(&client, &card, "complete")?,
        Command::Archive { card } => client.send(
            Method::PATCH,
            &["cards", &card],
            json!({ "archived": true }),
        )?,
        Command::Unarchive { card } => client.send(
            Method::PATCH,
            &["cards", &card],
            json!({ "archived": false }),
        )?,
    };
    output.show(&card, line);
    Ok(())
}

/// Links or unlinks, and says which pages the card has now.
fn link(client: &Client, output: Output, method: Method, card: &str, page: &str) -> Result<()> {
    let card = client.ask(method, &["cards", card, "pages", page], &[], None)?;
    output.show(&card, |card| match pages(card) {
        pages if pages.is_empty() => format!("{}\nno pages", line(card)),
        pages => format!("{}\npages: {pages}", line(card)),
    });
    Ok(())
}

/// The slugs of its pages, saying which are archived.
fn pages(card: &Value) -> String {
    let pages = card["pages"].as_array().into_iter().flatten();
    let pages = pages.map(|page| {
        let archived = if page["archived"] == true {
            " (archived)"
        } else {
            ""
        };
        format!("{}{archived}", text(page, "/slug"))
    });
    pages.collect::<Vec<_>>().join(", ")
}

fn frames(card: &Value) -> String {
    let frames = card["frames"].as_array().into_iter().flatten();
    let frames = frames.map(|frame| {
        let archived = if frame["archived"] == true {
            " (archived)"
        } else {
            ""
        };
        format!("{}{archived}", text(frame, "/id"))
    });
    frames.collect::<Vec<_>>().join(", ")
}

/// `complete` or `release`.
pub fn act(client: &Client, card: &str, verb: &str) -> Result<Value> {
    client.ask(Method::POST, &["cards", card, verb], &[], None)
}

pub fn heartbeat(client: &Client, card: &str, lease: Option<Duration>) -> Result<Value> {
    let body = match lease {
        None => json!({}),
        Some(lease) => json!({ "lease_seconds": lease.as_secs() }),
    };
    client.send(Method::POST, &["cards", card, "heartbeat"], body)
}

fn list(client: &Client, output: Output, filter: Filter) -> Result<()> {
    let yes = |name, given: bool| given.then(|| (name, "true".to_owned()));
    let mut query = Vec::new();
    for (name, value) in [
        (
            "project",
            filter.of.wanted_with(&[&filter.board, &filter.column]),
        ),
        ("board", filter.board),
        ("column", filter.column),
        ("kind", filter.kind),
        ("label", filter.label),
        ("assignee", filter.assignee),
        ("q", filter.search),
    ] {
        query.extend(value.map(|value| (name, value)));
    }
    query.extend(yes("ready", filter.ready));
    query.extend(yes("claimed", filter.claimed));
    query.extend(filter.unclaimed.then(|| ("claimed", "false".into())));
    query.extend(yes("archived", filter.archived));
    if filter.full && output.json {
        query.push(("view", "full".into()));
    }
    let list = client.list(&["cards"], &query, &filter.paging)?;
    show_list(output, &list, "no cards", line);
    Ok(())
}

fn edit(client: &Client, output: Output, edit: Edit) -> Result<()> {
    let key = edit.card.as_str();
    let mut patch = Map::new();
    if let Some(title) = edit.title {
        patch.insert("title".into(), title.into());
    }
    if let Some(body) = edit.body.read()? {
        if edit.base_version.is_none() {
            return Err(Failure::usage(format!(
                "--body replaces the whole text: say which version you read with --base-version \
                 N, so that nobody else's change is lost. `feedme card show {key}` prints it"
            )));
        }
        patch.insert("description".into(), body.into());
    }
    if let Some(all) = edit.labels {
        patch.insert("labels".into(), labels(all).into());
    }
    if let Some(priority) = edit.priority {
        patch.insert("priority".into(), priority.into());
    }
    if edit.unassign {
        patch.insert("assignee".into(), Value::Null);
    } else if let Some(assignee) = edit.assignee {
        patch.insert("assignee".into(), assignee.into());
    }
    let fold = |list| -> Vec<String> {
        let list = labels(list).into_iter();
        list.map(|label| label.to_lowercase()).collect()
    };
    let (add, remove) = (fold(edit.add_labels), fold(edit.remove_labels));
    if patch.is_empty() && add.is_empty() && remove.is_empty() {
        return Err(Failure::usage(
            "nothing to change: see `feedme card edit --help`",
        ));
    }

    // On the version given or, for an edit that may do without, on the current one, again if
    // another change gets in between: labels are worked out from the ones it has, and what is
    // said to be replaced is what was.
    let mut attempt = 1;
    let (before, after) = loop {
        let before = client.fetch(&["cards", key])?;
        if !add.is_empty() || !remove.is_empty() {
            let mut labels: Vec<&str> = words(&before["labels"]);
            labels.retain(|label| !remove.iter().any(|gone| gone == label));
            for label in &add {
                if !labels.contains(&label.as_str()) {
                    labels.push(label);
                }
            }
            patch.insert("labels".into(), json!(labels));
        }
        let base = edit.base_version.map(Value::from);
        let base = base.unwrap_or_else(|| before["version"].clone());
        patch.insert("version".into(), base);
        match client.send(Method::PATCH, &["cards", key], patch.clone().into()) {
            Ok(after) => break (before, after),
            Err(failure) if !failure.is_stale() => return Err(failure),
            Err(failure) if edit.base_version.is_some() => {
                return Err(failure.hint(&format!(
                    "Read it again with `feedme card show {key}`, take in what changed, and edit \
                     the new version"
                )));
            }
            Err(failure) if attempt == ATTEMPTS => return Err(failure),
            Err(_) => attempt += 1,
        }
    };
    output.show(&after, |after| {
        let mut said = line(after);
        for (name, field) in [
            ("title", "/title"),
            ("priority", "/priority"),
            ("assignee", "/assignee/name"),
        ] {
            let (old, new) = (text(&before, field), text(after, field));
            if old != new {
                said += &format!("\n{name}: \"{old}\" -> \"{new}\"");
            }
        }
        said
    });
    Ok(())
}

/// What a wait listens to.
pub enum Signal {
    /// Something changed that may have made a card ready.
    Changed,
    /// The stream of events cannot go on.
    Failed(Failure),
    /// The process was told to stop.
    Stop(Stop),
}

pub type Inbox = (Sender<Signal>, Receiver<Signal>);

/// Tries again this often even if nothing is heard, for what no event tells of.
const RETRY: Duration = Duration::from_secs(60);

/// Claims the card asked for. With `--wait`, blocks until there is one; `Stop` in the inbox ends
/// that, with the exit code of the signal.
///
/// If the connection fails with a claim under way, that card may be ours without us knowing which
/// it is. Nothing works on it until its lease runs out, and then it is anyone's again.
pub fn claim(
    client: &Arc<Client>,
    output: Output,
    args: &ClaimArgs,
    (sender, inbox): &Inbox,
) -> Result<Value> {
    // A card that is named is in the project that it is in.
    let project = match &args.card {
        Some(_) => args.of.clone().given(),
        None => args.of.clone().wanted_with(&[&args.board]),
    };
    let mut request = Map::new();
    for (name, value) in [
        ("card", &args.card),
        ("project", &project),
        ("label", &args.label),
        ("board", &args.board),
    ] {
        if let Some(value) = value {
            request.insert(name.into(), value.as_str().into());
        }
    }
    if let Some(lease) = args.lease {
        request.insert("lease_seconds".into(), lease.as_secs().into());
    }
    let request = Value::Object(request);
    let deadline = args.timeout.map(|timeout| Instant::now() + timeout);
    // From before the first attempt, so that nothing is missed between it and listening.
    let since = if args.wait { client.latest_event()? } else { 0 };
    let mut listening = false;
    let mut failures = 0;
    loop {
        let mut pause = RETRY;
        match client.send(Method::POST, &["cards", "claim"], request.clone()) {
            Ok(mut answer) => {
                failures = 0;
                let card = answer["card"].take();
                if !card.is_null() {
                    return Ok(card);
                }
                if !args.wait {
                    if output.json {
                        output.show(&json!({ "card": null }), |_| String::new());
                    }
                    return Err(Failure::nothing_ready());
                }
                if !listening {
                    listening = true;
                    output.note("nothing is ready: waiting");
                    listen(client.clone(), output, since, sender.clone());
                }
            }
            Err(failure) if args.wait && failure.exit == NETWORK => {
                if failures == 0 {
                    output.note(&format!("{}; trying again", failure.message()));
                }
                pause = backoff(failures);
                failures += 1;
            }
            Err(failure) => return Err(failure),
        }
        if let Some(deadline) = deadline {
            pause = pause.min(deadline.saturating_duration_since(Instant::now()));
        }
        let mut news = inbox.recv_timeout(pause);
        // One attempt answers for everything that changed until now.
        while let Ok(Signal::Changed) = news {
            match inbox.try_recv() {
                Ok(next) => news = Ok(next),
                Err(_) => break,
            }
        }
        match news {
            Ok(Signal::Changed) => {}
            Ok(Signal::Failed(failure)) => return Err(failure),
            Ok(Signal::Stop(stop)) => return Err(Failure::silent(stop.exit_code())),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                    if output.json {
                        output.show(&json!({ "card": null }), |_| String::new());
                    }
                    return Err(Failure::none_in_time());
                }
            }
        }
    }
}

/// Tells of the events that may make a card ready, until the process ends.
fn listen(client: Arc<Client>, output: Output, since: i64, sender: Sender<Signal>) {
    std::thread::spawn(move || {
        let mut events = Follow::new(&client, output, since);
        loop {
            let news = match events.next() {
                Ok(event) => {
                    let verb = text(&event, "/verb");
                    let of_card = text(&event, "/subject/type") == "card";
                    // Claims, comments and order make nothing ready, and claims come in numbers.
                    let idle = [
                        "claimed",
                        "commented",
                        "comment_edited",
                        "reordered",
                        "file_attached",
                        "file_removed",
                    ];
                    if of_card && idle.contains(&verb) {
                        continue;
                    }
                    Signal::Changed
                }
                Err(failure) => Signal::Failed(failure),
            };
            let last = matches!(news, Signal::Failed(_));
            if sender.send(news).is_err() || last {
                return;
            }
        }
    });
}

/// A card on one line, from its summary or from the whole of it.
pub fn line(card: &Value) -> String {
    let either = |short: &'static str, long: &'static str| match text(card, short) {
        "" => text(card, long),
        text => text,
    };
    // Lists say it, where there are several.
    let project = card["project"].as_str();
    let project = project.map(|project| format!(" of {project}"));
    let mut line = format!(
        "{} {} [{}{}]",
        text(card, "/key"),
        text(card, "/title"),
        either("/column", "/column/name"),
        project.unwrap_or_default()
    );
    let priority = text(card, "/priority");
    if !priority.is_empty() && priority != "none" {
        line += &format!(" {priority}");
    }
    for label in words(&card["labels"]) {
        line += &format!(" #{label}");
    }
    for (name, value) in [
        ("for", either("/assignee", "/assignee/name")),
        ("claimed by", either("/claimed_by", "/claim/agent/name")),
    ] {
        if !value.is_empty() {
            line += &format!(", {name} {value}");
        }
    }
    let blockers = blockers(card);
    if !blockers.is_empty() {
        line += &format!(", blocked by {}", blockers.join(" "));
    }
    if card["archived"] == true || card["archived_at"].is_string() {
        line += ", archived";
    }
    line
}

/// The keys of the cards that it still waits for.
fn blockers(card: &Value) -> Vec<&str> {
    let links = card["blocked_by"].as_array().into_iter().flatten();
    links
        .filter(|link| link["done"] != true)
        .filter_map(|link| link.as_str().or(link["key"].as_str()))
        .collect()
}

pub fn describe(card: &Value) -> String {
    let mut said = format!("{} {}\n", text(card, "/key"), text(card, "/title"));
    let links = |name: &str| {
        let links = card[name].as_array().into_iter().flatten();
        let links = links.map(|link| {
            let done = if link["done"] == true { " (done)" } else { "" };
            format!("{}{done}", text(link, "/key"))
        });
        links.collect::<Vec<_>>().join(", ")
    };
    let claim = |name: &str| {
        let claim = &card[name];
        if claim.is_object() {
            let agent = text(claim, "/agent/name");
            format!("{agent}, until {}", when(claim, "/expires_at"))
        } else {
            String::new()
        }
    };
    let column = format!(
        "{} ({}) of {}",
        text(card, "/column/name"),
        text(card, "/column/kind"),
        text(card, "/board/name")
    );
    let comments = match card["comments"].as_i64() {
        Some(count) if count > 0 => count.to_string(),
        _ => String::new(),
    };
    for (name, value) in [
        ("column", column),
        ("version", card["version"].to_string()),
        ("ready", card["ready"].to_string()),
        ("priority", text(card, "/priority").replace("none", "")),
        ("labels", words(&card["labels"]).join(", ")),
        ("assignee", text(card, "/assignee/name").into()),
        ("claimed by", claim("claim")),
        ("claim lost by", claim("expired_claim")),
        ("blocked by", links("blocked_by")),
        ("blocks", links("blocks")),
        ("pages", pages(card)),
        ("frames", frames(card)),
        ("mentioned in", mentioned_in(card)),
        ("comments", comments),
        ("archived", when(card, "/archived_at")),
    ] {
        if !value.is_empty() {
            said += &format!("{name}: {value}\n");
        }
    }
    said += &attachment::lines(card, &format!("--card {}", text(card, "/key")));
    match text(card, "/description") {
        "" => said,
        description => format!("{said}\n{description}"),
    }
}

/// A card's key, or a page's slug.
fn place_of(mention: &Value) -> String {
    match text(mention, "/key") {
        "" if text(mention, "/kind") == "frame" => format!("frame {}", text(mention, "/id")),
        "" => format!("page {}", text(mention, "/slug")),
        key => key.into(),
    }
}

fn mentioned_in(card: &Value) -> String {
    let mentions = &card["mentioned_in"];
    let places = mentions["items"].as_array().into_iter().flatten();
    let places = places.map(place_of).collect::<Vec<_>>().join(", ");
    match mentions["next_cursor"].is_string() {
        true => format!("{places} and more (card mentions)"),
        false => places,
    }
}

fn describe_comment(comment: &Value) -> String {
    let edited = if comment["edited_at"].is_string() {
        ", edited"
    } else {
        ""
    };
    format!(
        "{} {}{edited} ({})\n{}\n",
        text(comment, "/author/name"),
        when(comment, "/created_at"),
        text(comment, "/id"),
        text(comment, "/body").trim_end()
    )
}
