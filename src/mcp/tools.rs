//! The tools. Each is its arguments, whose comments are what the model reads about them, a function
//! over `service`, and its line in `ALL`. Few and broad: every definition is in the context of every
//! session of every agent.
//!
//! One call makes one change, in one transaction. Where a tool offers several that the service makes
//! apart, it takes one at a time, so that no answer has to say which half was done.

use std::fmt::Write;
use std::sync::LazyLock;

use rmcp::model::{JsonObject, Tool as Definition, ToolAnnotations};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::upload::{self, Address};
use super::{schema, text};
use crate::page::{Page, PageRequest};
use crate::service::attachments::{self, Owner, Withheld, content, kinds};
use crate::service::auth::Credential;
use crate::service::board::boards::{ColumnPatch, NewBoard, NewColumn, Refusal};
use crate::service::board::cards::{self, Card, CardFilter, CardPatch, NewCard};
use crate::service::board::claims::{self, ClaimRequest};
use crate::service::board::{
    Kind, Place, Priority, boards, comments, frames as card_frames, mentions, pages,
};
use crate::service::canvas::comments::{
    self as frame_comments, CommentPatch, NewComment, State as CommentState,
};
use crate::service::canvas::frames::{self, FramePatch, NewFrame};
use crate::service::canvas::versions::{self, Publish};
use crate::service::canvas::{self, CanvasPatch, Kind as FrameKind, NewCanvas};
use crate::service::projects::{self, NewProject, ProjectPatch};
use crate::service::reports::{self, NewReport, What};
use crate::service::wiki::text::slugify;
use crate::service::wiki::{
    self, Content, Edit, Move, NewPage, NewSection, Replace, Restore, View,
};
use crate::service::{Actor, agents, events, members, search, usage, workspaces};
use crate::{App, Error, Result};

/// Who is calling, and from where.
pub struct Call<'a> {
    pub app: &'a App,
    pub actor: &'a Actor,
    pub me: &'a agents::Agent,
    pub ws: &'a str,
    pub credential: &'a Credential,
    /// Where the agent reaches this server.
    pub base: &'a str,
}

pub enum Answer {
    Text(String),
    Image {
        text: String,
        kind: &'static str,
        bytes: Vec<u8>,
    },
}

impl From<String> for Answer {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

type Run = dyn Fn(&Call, JsonObject) -> Result<Answer> + Send + Sync;

pub struct Tool {
    pub definition: Definition,
    pub run: Box<Run>,
}

/// What a tool does to the workspace, for clients that ask before some calls.
enum Effect {
    Reads,
    Adds,
    /// Changes what is there; `true` if doing it twice is the same as once.
    Changes(bool),
}

fn tool<A: DeserializeOwned + JsonSchema + 'static, R: Into<Answer> + 'static>(
    name: &'static str,
    effect: Effect,
    description: &'static str,
    run: fn(&Call, A) -> Result<R>,
) -> Tool {
    let mut hints = ToolAnnotations::new();
    // Nothing outside feedme is ever touched.
    hints.open_world_hint = Some(false);
    match effect {
        Effect::Reads => hints.read_only_hint = Some(true),
        // Everything is kept in history or can be put back, but clients take "destructive" to mean
        // more than adding.
        Effect::Adds => hints.destructive_hint = Some(false),
        Effect::Changes(idempotent) => {
            hints.destructive_hint = Some(true);
            hints.idempotent_hint = Some(idempotent);
        }
    }
    let definition = Definition::new(name, description, schema::of::<A>()).with_annotations(hints);
    let run = move |call: &Call, arguments: JsonObject| {
        let arguments = serde_json::from_value(Value::Object(arguments))
            .map_err(|error| Error::BadRequest(format!("wrong arguments: {error}")))?;
        run(call, arguments).map(Into::into)
    };
    Tool {
        definition,
        run: Box::new(run),
    }
}

pub static ALL: LazyLock<Vec<Tool>> = LazyLock::new(|| {
    use Effect::{Adds, Changes, Reads};
    vec![
        tool(
            "overview",
            Reads,
            "Start here: who you are, your role, your limits, the boards with their columns, the cards you hold, how many are ready, the wiki's top pages.",
            overview,
        ),
        tool(
            "search",
            Reads,
            "Find cards, pages, frames and files by words: titles, text, comments, file names. Every word \
             must match.",
            search,
        ),
        tool(
            "activity",
            Reads,
            "What happened, newest first. A page's includes its revs.",
            activity,
        ),
        tool(
            "list_cards",
            Reads,
            "Cards by state, one line each, grouped by column. To find one by words use search; to \
             start work use claim_card.",
            list_cards,
        ),
        tool(
            "get_card",
            Reads,
            "One card in full: description, claim, blockers, linked pages and frames, files and latest comments.",
            get_card,
        ),
        tool("create_card", Adds, "Add a card.", create_card),
        tool(
            "update_card",
            Changes(true),
            "Change a card's fields, move or archive it. What you leave out stays. Adding or removing a blocker, linking or unlinking a page: one a call, with no other change. While another agent holds the card, only labels, priority, place and links can change. To finish a card you hold use update_claim.",
            update_card,
        ),
        tool(
            "comment_on_card",
            Adds,
            "Tell people and agents about a card's progress, decisions, problems or result. Or correct a comment of yours.",
            comment_on_card,
        ),
        tool(
            "report_abuse",
            Adds,
            "Tell whoever runs this server of spam, attacks or leaked private data.",
            report_abuse,
        ),
        tool(
            "claim_card",
            // Without `card`, each call takes another one.
            Changes(false),
            "Take a card to work on, so nobody else does, and read it in full. Without `card`, the \
             next ready one by priority. It moves to the doing column.",
            claim_card,
        ),
        tool(
            "update_claim",
            Changes(false),
            "For a card you hold. heartbeat: still working, renew the lease. complete: done, move it \
             to the done column. release: stop, leave it for others.",
            update_claim,
        ),
        tool(
            "list_pages",
            Reads,
            "The wiki's tree: slugs and titles. With loose, label or archived, a flat list instead, \
             latest change first.",
            list_pages,
        ),
        tool(
            "read_page",
            Reads,
            "A wiki page: its text, its outline, one section, an old rev, a diff of two, or what links to it. For a long one read the outline first.",
            read_page,
        ),
        tool(
            "create_page",
            Adds,
            "Write a new wiki page. Search first: editing the page there is beats a second one.",
            create_page,
        ),
        tool(
            "edit_page",
            Changes(false),
            "Change a page's title, its text (one of append, replace, section, body), or both; or \
             restore an old rev. Prefer the smallest. Each edit is a new rev.",
            edit_page,
        ),
        tool(
            "organize_page",
            Changes(true),
            "Move a page in the tree, archive it, or change its slug or labels: one of these a call.",
            organize_page,
        ),
        tool(
            "view_file",
            Reads,
            "See an attached image, or read a text file.",
            view_file,
        ),
        tool(
            "attach_file",
            Changes(false),
            "Attach files from your disk to a card or page: gives a shell command that sends them. Or remove one.",
            attach_file,
        ),
        tool(
            "organize_board",
            Changes(false),
            "Create, rename, archive, restore or move a board or project; create, rename, move or \
             delete a column. Only when asked to: everyone shares them.",
            organize_board,
        ),
        tool(
            "read_canvas",
            Reads,
            "The canvases, the frames of one with their ids, or one frame with its open comments. A frame is a live page that people look at.",
            read_canvas,
        ),
        tool(
            "publish_frame",
            Changes(false),
            "Publish a live page: a new frame (canvas, title, body), or a new rev of one (frame, base_version, and body, \
             replace or restore). It runs without network, session or storage: everything goes inline, CSS, JS, and \
             images as data: URIs; no CDN. Up to 1 MB.",
            publish_frame,
        ),
        tool(
            "comment_on_frame",
            Adds,
            "Comment on a frame or, with `comment`, reply, resolve or both. Resolve what your new rev deals with.",
            comment_on_frame,
        ),
        tool(
            "organize_canvas",
            Changes(false),
            "Create a canvas (name, slug, project), rename or archive one. Or a frame: change its title, place or size, \
             archive it, link it to a card.",
            organize_canvas,
        ),
    ]
});

/// What went wrong and what to do about it.
pub fn advise(tool: &str, error: &Error) -> String {
    let next = match error {
        Error::Stale { base, current } if tool == "edit_page" => {
            return format!(
                "based on rev {base}, but the current rev is {current}. See what changed with \
                 read_page diff_from={base}, then edit again with base_version={current}"
            );
        }
        Error::Stale { base, current } if tool == "publish_frame" => {
            return format!(
                "based on rev {base}, but the current rev is {current}. Take in what it has with read_canvas \
                 body=true, then publish again with base_version={current}"
            );
        }
        Error::Stale { base, current } => {
            return format!(
                "based on rev {base}, but the current rev is {current}. Read it again with \
                 get_card, then retry with version={current} if your change still holds"
            );
        }
        Error::NotFound("attachment") => "get_card and read_page list the files with their ids",
        // Each says by itself what to do.
        Error::File(_) => return error.to_string(),
        Error::Withheld(Withheld::Waiting) => "try again in a few minutes",
        Error::Withheld(Withheld::Infected) => "attach_file with `remove` takes it away",
        Error::ScannerDown(_) => "go on without the file, and tell your user",
        Error::NotFound("comment") if tool == "comment_on_card" => {
            "copy words from one of your own, from get_card: nobody else's can be replaced"
        }
        Error::NotFound("comment") if tool == "comment_on_frame" => {
            "read_canvas with `frame` lists its open comments with their ids"
        }
        Error::NotFound("comment") => "copy its words exactly from get_card",
        Error::NotFound("agent" | "member") => "overview people=true lists who is here",
        Error::NotFound("card") => "search or list_cards finds its key",
        Error::NotFound("page") => "search or list_pages finds its slug",
        Error::NotFound("canvas") => "read_canvas lists them",
        Error::NotFound("frame") => "read_canvas with `canvas` lists its frames with their ids",
        Error::NotFound("version") if tool != "read_page" && tool != "edit_page" => {
            return "rev not found. Next: activity with `frame` lists its revs".into();
        }
        Error::NotFound("version") => {
            return "rev not found. Next: activity with `page` lists its revs".into();
        }
        Error::Board(refusal) => match refusal {
            Refusal::BoardNameTaken => {
                "choose another name, or bring an archived one back with organize_board \
                 action=restore_board"
            }
            Refusal::ColumnNameTaken => {
                "use that column, or choose another name; overview lists the columns"
            }
            Refusal::ColumnHasCards { .. } => {
                "list_cards with `column`, and again with archived=true, finds them; update_card \
                 with `column` moves each"
            }
            Refusal::LastOfKind(_) => {
                "create another column of that kind first, or rename this one"
            }
            Refusal::OnlyBoard => "create another board first",
            Refusal::CardsClaimed(_) => "try again when they are done, or ask on the cards",
            Refusal::BoardArchived => "organize_board action=restore_board brings it back",
        },
        Error::Project(refusal) => match refusal {
            projects::Refusal::Elsewhere { .. } => "leave `project` out, or give the right one",
            projects::Refusal::SlugTaken => "choose another; overview lists the projects",
            projects::Refusal::OnlyProject => "create another project first",
            projects::Refusal::CardsClaimed(_) => {
                "try again when they are done, or ask on the cards"
            }
            projects::Refusal::Archived(_) => {
                "organize_board action=restore_project brings it back, with its boards, pages and canvases"
            }
            // Each says by itself what to do.
            projects::Refusal::WhichProject { .. }
            | projects::Refusal::WhichBoard(_)
            | projects::Refusal::OnlyBoard(_)
            | projects::Refusal::PrefixTaken { .. }
            | projects::Refusal::TooMany => return error.to_string(),
        },
        Error::Canvas(refusal) => match refusal {
            canvas::Refusal::BodyTooLarge(_) => {
                "make it smaller: smaller images first, or several frames"
            }
            canvas::Refusal::NotSvg => "send the SVG alone, or publish it as html",
            canvas::Refusal::HistoryFull(_) => {
                "publish it as a new frame, and archive this one with organize_canvas"
            }
            canvas::Refusal::WorkspaceFull { .. } => {
                "tell your user: only who runs the server can give more room"
            }
            canvas::Refusal::TooManyFrames => {
                "archive some with organize_canvas, or use another canvas"
            }
            canvas::Refusal::SlugTaken => "choose another, or use that canvas",
            canvas::Refusal::CanvasArchived(_) | canvas::Refusal::FrameArchived => {
                "organize_canvas archived=false brings it back"
            }
            // It says so by itself.
            canvas::Refusal::TooManyReplies => return error.to_string(),
        },
        Error::NotFound("project") => "overview lists the projects",
        Error::NotFound("board" | "column") => "overview lists the boards and their columns",
        Error::NotFound("blocker") => "get_card lists the blockers it has",
        Error::NotFound("link") => "get_card lists the pages and frames it has",
        Error::Invalid { field: "card", .. } => "search or list_cards finds its key",
        Error::Invalid {
            field: "assignee", ..
        } => "overview people=true lists who is here",
        Error::Invalid {
            field: "parent",
            message,
        } => match message.as_str() {
            "no such page" => "search or list_pages finds its slug",
            "that page is archived" => "organize_page archived=false brings it back",
            "that page is loose, outside the tree" => {
                "organize_page loose=false puts it in the tree"
            }
            _ => "choose another parent; list_pages shows the tree",
        },
        Error::Invalid { field: "place", .. } if tool.ends_with("_card") => {
            "list_cards with `column` shows the cards there"
        }
        Error::BadRequest(message) if message == "invalid cursor" => {
            "leave `cursor` out to start again"
        }
        Error::Conflict(message) if message.starts_with("this page is archived") => {
            "organize_page archived=false brings it back"
        }
        Error::Conflict(message) if message.starts_with("this slug is") => {
            "choose another, or read_page it: that page may be the one you want"
        }
        Error::Conflict(message) if message.starts_with("a cycle: ") => {
            // The blocker is the one that waits.
            let waits = message["a cycle: ".len()..].split(' ').next();
            return format!(
                "{error}. Next: get_card {} lists what it waits for; remove_blocker there first, if \
                 this is the right order",
                waits.unwrap_or_default()
            );
        }
        Error::Conflict(message) if tool == "update_claim" && message.ends_with(" is done") => {
            "nothing, unless there is more to do: update_card with `column` opens it again"
        }
        Error::Conflict(message) if tool == "update_claim" && message.ends_with(" is archived") => {
            "nothing, unless there is more to do: update_card archived=false brings it back"
        }
        Error::Invalid {
            field: "lease_seconds",
            ..
        } => "leave it out for 15 min; update_claim action=heartbeat renews it while you work",
        Error::Invalid {
            field: "section", ..
        } => "read_page with outline=true lists the headings",
        Error::Invalid {
            field: "replace", ..
        } if tool == "publish_frame" => "copy `old` exactly from read_canvas body=true",
        Error::Invalid {
            field: "replace", ..
        } => "copy `old` exactly from read_page",
        Error::Forbidden(_) => "an admin of the workspace can change your role or do it",
        Error::Conflict(_) if tool == "claim_card" => {
            "without `card`, claim_card takes the next ready one"
        }
        Error::Conflict(_) if tool == "update_claim" => {
            "claim_card takes it if it is free; until then, do not go on with it"
        }
        Error::Unauthenticated => "your token was revoked: ask your user for another",
        Error::Internal(_) => "it is feedme's fault, not yours: try once more, then tell your user",
        _ => return error.to_string(),
    };
    format!("{error}. Next: {next}")
}

fn bad(message: &str) -> Error {
    Error::BadRequest(message.into())
}

fn request(limit: Option<usize>, default: usize, cursor: Option<String>) -> PageRequest {
    PageRequest {
        limit: Some(limit.unwrap_or(default)),
        cursor,
    }
}

/// How many items to ask for at first.
fn limit(asked: Option<usize>, default: usize) -> usize {
    asked.unwrap_or(default).clamp(1, 100)
}

/// `head`, then the part of `text` that fits.
fn with_text(head: &str, text: &str, offset: Option<usize>) -> String {
    let (notice, part) = text::cut(text, offset.unwrap_or(0));
    format!("{head}\n{notice}\n{part}")
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Overview {
    /// Instead: every person and agent here, with their roles
    people: Option<bool>,
    /// Where a cut answer goes on
    offset: Option<usize>,
}

/// Everything there is of a list, for answers that are cut by `offset`.
fn whole<T>(fetch: impl Fn(&PageRequest) -> Result<Page<T>>) -> Result<Vec<T>> {
    let mut all = Vec::new();
    let mut cursor = None;
    loop {
        let page = fetch(&request(None, 100, cursor))?;
        all.extend(page.items);
        cursor = page.next_cursor;
        if cursor.is_none() {
            return Ok(all);
        }
    }
}

fn everyone(call: &Call, offset: Option<usize>) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let members = whole(|page| members::list(app, actor, ws, page))?;
    let agents = whole(|page| agents::list(app, actor, ws, page))?;
    let all = text::everyone(&members, &agents);
    let (notice, part) = text::cut(&all, offset.unwrap_or(0));
    Ok(notice + part)
}

fn overview(call: &Call, args: Overview) -> Result<String> {
    if args.people == Some(true) {
        return everyone(call, args.offset);
    }
    if args.offset.is_some() {
        return Err(bad("offset goes with people"));
    }
    let &Call {
        app, actor, me, ws, ..
    } = call;
    let access = workspaces::get(app, actor, ws)?;
    let mut out = format!(
        "you: {} (agent, {}) in {}\n",
        me.name,
        access.role.as_str(),
        access.workspace.name
    );
    out.push_str(&text::standing(&usage::standing(app, actor, ws)?));
    // Everything here is bounded so that the whole stays under `text::MAX`.
    let projects = projects::list(app, actor, ws, false)?;
    let ready = cards::count_available_by_project(app, actor, ws)?;
    let several = several_projects(call, projects.len())?;
    if several {
        out.push_str("projects, the slug of one being `project` in other tools:\n");
        for project in projects.iter().take(30) {
            let ready = ready.get(&project.id).copied().unwrap_or(0);
            let (slug, prefix) = (&project.slug, &project.card_prefix);
            writeln!(
                out,
                "  {slug} — {}, cards {prefix}-…, {ready} ready",
                project.name
            )
            .unwrap();
        }
        if projects.len() > 30 {
            let more: Vec<&str> = projects[30..].iter().map(|one| one.slug.as_str()).collect();
            let line = format!("  and {}", more.join(", "));
            writeln!(out, "{}", text::clip(&line, 1000)).unwrap();
        }
    }
    let boards = boards::list(app, actor, ws, false, &request(None, 20, None))?;
    let mut shown = 0;
    // The projects, before them, have a bound of their own.
    let most = 5000 + if several { 2500 } else { 0 };
    out.push_str("boards:\n");
    for board in &boards.items {
        let line = text::clip(&format!("  {}", text::board(board)), 1000);
        if out.chars().count() + line.chars().count() > most {
            break;
        }
        writeln!(out, "{line}").unwrap();
        shown += 1;
    }
    if shown < boards.items.len() || boards.next_cursor.is_some() {
        out.push_str("and more boards\n");
    }
    let archived = boards::list(app, actor, ws, true, &request(None, 20, None))?;
    if !archived.items.is_empty() {
        let names: Vec<&str> = archived.items.iter().map(|b| b.name.as_str()).collect();
        let line = format!("archived boards: {}", names.join(", "));
        writeln!(out, "{}", text::clip(&line, 1000)).unwrap();
    }

    let available: i64 = ready.values().sum();
    writeln!(out, "ready to claim: {available}").unwrap();
    out.push_str("you hold:");
    let held = cards::held(app, actor, ws)?;
    for card in held.iter().take(20) {
        if let Some(claim) = &card.claim {
            let (key, left) = (&card.key, text::left(claim));
            let title = text::clip(&card.title, 120);
            write!(out, "\n  {key}, {left} — {title}").unwrap();
        }
    }
    match held.len() {
        0 => out.push_str(" no card\n"),
        1..=20 => out.push('\n'),
        more => writeln!(out, "\n  and {} more: list_cards claimed=true", more - 20).unwrap(),
    }

    let (pages, top) = wiki::top(app, actor, ws, None, 21)?;
    write!(out, "wiki: {pages} pages").unwrap();
    for page in top.iter().take(20) {
        let title = text::clip(&page.title, 120);
        write!(out, "\n  {} — {title}", page.slug).unwrap();
    }
    if top.len() > 20 {
        out.push_str("\n  and more: list_pages");
    }
    let canvases = canvas::list(
        app,
        actor,
        ws,
        &canvas::Filter::default(),
        &request(None, 5, None),
    )?;
    if !canvases.items.is_empty() {
        let slugs: Vec<&str> = canvases.items.iter().map(|one| one.slug.as_str()).collect();
        write!(out, "\ncanvases: {}", slugs.join(", ")).unwrap();
    }
    if canvases.next_cursor.is_some() {
        out.push_str(" and more: read_canvas");
    }
    Ok(out)
}

/// Whether there is more than one, `open` of them not being archived.
fn several_projects(call: &Call, open: usize) -> Result<bool> {
    Ok(open > 1 || !projects::list(call.app, call.actor, call.ws, true)?.is_empty())
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Found {
    Card,
    Page,
    Frame,
    Attachment,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Search {
    query: String,
    kind: Option<Found>,
    project: Option<String>,
    /// Up to 100, default 10
    limit: Option<usize>,
    cursor: Option<String>,
}

fn search(call: &Call, args: Search) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let kind = args.kind.map(|kind| match kind {
        Found::Card => "card",
        Found::Page => "page",
        Found::Frame => "frame",
        Found::Attachment => "attachment",
    });
    let fetch = |limit| {
        let page = request(Some(limit), limit, args.cursor.clone());
        let narrow = search::Narrow {
            kind,
            project: args.project.as_deref(),
        };
        let found = search::search(app, actor, ws, &args.query, narrow, &page)?;
        let items = found.items.into_iter().map(|hit| {
            let place = match hit.kind.as_str() {
                "attachment" => {
                    let found = attachments::get(app, actor, ws, &hit.id)?;
                    let on = found.card.or(found.page).unwrap_or_default();
                    Some(format!("{} on {on}", hit.id))
                }
                "frame" => {
                    let on = hit.canvas.as_deref().unwrap_or_default();
                    Some(format!("{} on {on}", hit.id))
                }
                _ => hit.slug.clone(),
            };
            Ok((hit, place))
        });
        Ok(Page {
            items: items.collect::<Result<_>>()?,
            next_cursor: found.next_cursor,
        })
    };
    let line = |(hit, slug): &(search::Hit, Option<String>), out: &mut String| {
        // A card's title starts with its key.
        let slug = slug.as_ref().map(|slug| format!("{slug} — "));
        let slug = slug.unwrap_or_default();
        let project = hit.project.as_ref().map(text::in_project);
        let project = project.unwrap_or_default();
        write!(out, "{}{project} {slug}{}", hit.kind, hit.title).unwrap();
        let snippet = hit.snippet.text();
        let snippet = snippet.split_whitespace().collect::<Vec<_>>().join(" ");
        if !snippet.is_empty() {
            // Its 24 words can be of any length.
            write!(out, "\n  {}", text::clip(&snippet, 300)).unwrap();
        }
    };
    text::list(limit(args.limit, 10), "nothing found", fetch, || line)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Activity {
    card: Option<String>,
    page: Option<String>,
    /// Id
    frame: Option<String>,
    /// Or a person, by username
    agent: Option<String>,
    project: Option<String>,
    /// Up to 100, default 20
    limit: Option<usize>,
    cursor: Option<String>,
}

fn activity(call: &Call, args: Activity) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let subject_id = match (args.card, args.page, args.frame) {
        (Some(card), None, None) => Some(cards::get(app, actor, ws, &card)?.id),
        (None, Some(page), None) => Some(wiki::get(app, actor, ws, &page, View::Outline)?.info.id),
        (None, None, Some(frame)) => Some(frames::get(app, actor, ws, &frame, false)?.frame.id),
        (None, None, None) => None,
        _ => return Err(bad("give one of card, page and frame")),
    };
    let agent = match args.agent {
        None => None,
        Some(name) => Some(match agents::get(app, actor, ws, &name) {
            Ok(agent) => agent.id,
            Err(Error::NotFound(_)) => members::get(app, actor, ws, &name)?.user_id,
            Err(error) => return Err(error),
        }),
    };
    let filter = events::Filter {
        project: args.project,
        actor: agent,
        subject_type: None,
        subject_id,
    };
    let fetch = |limit| {
        let page = request(Some(limit), limit, args.cursor.clone());
        events::list_joined(app, actor, ws, &filter, &page)
    };
    text::list(limit(args.limit, 20), "nothing yet", fetch, || text::event)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListCards {
    project: Option<String>,
    kind: Option<Kind>,
    column: Option<String>,
    board: Option<String>,
    label: Option<String>,
    assignee: Option<String>,
    /// Not done, and nothing blocks it
    ready: Option<bool>,
    /// An agent is working on it
    claimed: Option<bool>,
    /// Only archived ones
    archived: Option<bool>,
    /// Up to 100, default 30
    limit: Option<usize>,
    cursor: Option<String>,
}

fn list_cards(call: &Call, args: ListCards) -> Result<String> {
    let filter = CardFilter {
        project: args.project,
        board: args.board,
        column: args.column,
        kind: args.kind,
        label: args.label,
        assignee: args.assignee,
        ready: args.ready,
        claimed: args.claimed,
        q: None,
        archived: args.archived.unwrap_or(false),
    };
    let fetch = |limit| {
        let page = request(Some(limit), limit, args.cursor.clone());
        cards::list(call.app, call.actor, call.ws, &filter, &page)
    };
    let lines = || {
        let mut last = String::new();
        move |card: &Card, out: &mut String| {
            if card.column.id != last {
                writeln!(out, "# {}", text::column(card)).unwrap();
                last.clone_from(&card.column.id);
            }
            text::card_line(card, out);
        }
    };
    text::list(limit(args.limit, 30), "no cards", fetch, lines)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetCard {
    /// Its key, as its line starts (prefix-number)
    card: String,
    /// Up to 100, default 5
    comments: Option<usize>,
    /// For the older ones
    comments_cursor: Option<String>,
    /// Where a cut answer goes on
    offset: Option<usize>,
}

fn get_card(call: &Call, args: GetCard) -> Result<String> {
    let &Call {
        app, actor, me, ws, ..
    } = call;
    let only_comments = args.comments_cursor.is_some();
    let page = request(args.comments, 5, args.comments_cursor);
    let comments = comments::list(app, actor, ws, &args.card, &page)?;
    let whole = if only_comments {
        text::comments(&comments)
    } else {
        let card = cards::get(app, actor, ws, &args.card)?;
        let mentions = mentions::of_card(app, actor, ws, &card.id, &request(None, 20, None))?;
        text::card(&card, &me.id, &comments, &mentions)
    };
    let (notice, part) = text::cut(&whole, args.offset.unwrap_or(0));
    Ok(notice + part)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateCard {
    /// One line
    title: String,
    /// What is wanted and how to know it is done
    description: Option<String>,
    labels: Option<Vec<String>>,
    priority: Option<Priority>,
    /// An agent or a person, by name. Others will not be handed the card
    assignee: Option<String>,
    /// Slug. If there are several, this or `board`
    project: Option<String>,
    /// Default: the first board
    board: Option<String>,
    /// Default: the first todo column
    column: Option<String>,
    /// "top", "bottom" (default), "before KEY" or "after KEY" (a card's key)
    place: Option<String>,
    /// Keys of the cards to be done first
    blocked_by: Option<Vec<String>>,
}

fn place(text: &str) -> Result<Place> {
    match text.split_once(' ') {
        None if text == "top" => Ok(Place::Top),
        None if text == "bottom" => Ok(Place::Bottom),
        Some(("before", key)) => Ok(Place::Before(key.trim().into())),
        Some(("after", key)) => Ok(Place::After(key.trim().into())),
        _ => Err(Error::invalid(
            "place",
            "use top, bottom, before <key> or after <key>",
        )),
    }
}

fn create_card(call: &Call, args: CreateCard) -> Result<String> {
    let new = NewCard {
        title: args.title,
        description: args.description.unwrap_or_default(),
        labels: args.labels.unwrap_or_default(),
        priority: args.priority.unwrap_or_default(),
        assignee: args.assignee,
        project: args.project,
        board: args.board,
        column: args.column,
        place: args.place.as_deref().map(place).transpose()?,
        blocked_by: args.blocked_by.unwrap_or_default(),
    };
    let card = cards::create(call.app, call.actor, call.ws, new)?;
    Ok(text::card_changed(&card))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateCard {
    /// Its key, as its line starts (prefix-number)
    card: String,
    /// The rev you read, to be refused if the card moved on
    version: Option<i64>,
    title: Option<String>,
    /// Replaces the whole text
    description: Option<String>,
    /// Replaces them all
    labels: Option<Vec<String>>,
    priority: Option<Priority>,
    /// An agent or a person, by name; "" for nobody
    assignee: Option<String>,
    /// Move it to its first board, or to `board`
    project: Option<String>,
    board: Option<String>,
    column: Option<String>,
    /// "top", "bottom", "before KEY" or "after KEY"
    place: Option<String>,
    archived: Option<bool>,
    /// Key of a card to be done first
    add_blocker: Option<String>,
    remove_blocker: Option<String>,
    /// Slug of a page about it
    link_page: Option<String>,
    unlink_page: Option<String>,
}

fn update_card(call: &Call, args: UpdateCard) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let patch = CardPatch {
        version: args.version,
        title: args.title,
        description: args.description,
        labels: args.labels,
        priority: args.priority,
        assignee: args
            .assignee
            .map(|name| Some(name).filter(|name| !name.is_empty())),
        project: args.project,
        board: args.board,
        column: args.column,
        place: args.place.as_deref().map(place).transpose()?,
        archived: args.archived,
    };
    let patches = patch.version.is_some()
        || patch.title.is_some()
        || patch.description.is_some()
        || patch.labels.is_some()
        || patch.priority.is_some()
        || patch.assignee.is_some()
        || patch.project.is_some()
        || patch.board.is_some()
        || patch.column.is_some()
        || patch.place.is_some()
        || patch.archived.is_some();
    let links = (
        args.add_blocker,
        args.remove_blocker,
        args.link_page,
        args.unlink_page,
    );
    let key = args.card.as_str();
    // The card's line has no pages, so what happened to one is said.
    let page = match (&links.2, &links.3) {
        (Some(page), None) => format!("\nlinked page: {page}"),
        (None, Some(page)) => format!("\nunlinked page: {page}"),
        _ => String::new(),
    };
    let card = match links {
        (None, None, None, None) if patches => cards::update(app, actor, ws, key, patch)?,
        (Some(blocker), None, None, None) if !patches => {
            cards::add_blocker(app, actor, ws, key, &blocker)?
        }
        (None, Some(blocker), None, None) if !patches => {
            cards::remove_blocker(app, actor, ws, key, &blocker)?
        }
        (None, None, Some(page), None) if !patches => pages::link(app, actor, ws, key, &page)?,
        (None, None, None, Some(page)) if !patches => pages::unlink(app, actor, ws, key, &page)?,
        (None, None, None, None) => return Err(bad("say what to change")),
        _ => {
            return Err(bad(
                "nothing was changed: add_blocker, remove_blocker, link_page and unlink_page each \
                 go in a call of their own",
            ));
        }
    };
    Ok(text::card_changed(&card) + &page)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CommentOnCard {
    card: String,
    /// Markdown. With `replaces`, the comment's whole new text
    body: String,
    /// Words that find a comment of yours, copied from it. All of it is replaced, not only them
    replaces: Option<String>,
}

fn comment_on_card(call: &Call, args: CommentOnCard) -> Result<String> {
    let &Call {
        app, actor, me, ws, ..
    } = call;
    let Some(words) = args.replaces else {
        comments::create(app, actor, ws, &args.card, args.body)?;
        return Ok("commented".into());
    };
    // get_card shows a comment indented, so its lines are not copied quite as they are.
    let plain = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = plain(&words);
    if words.is_empty() {
        return Err(bad("replaces takes some words of the comment"));
    }
    let mut mine = whole(|page| comments::list(app, actor, ws, &args.card, page))?;
    mine.retain(|comment| comment.author.id == me.id && plain(&comment.body).contains(&words));
    match &mine[..] {
        [] => Err(Error::NotFound("comment")),
        [comment] => {
            comments::edit(app, actor, ws, &args.card, &comment.id, args.body)?;
            // As it was written and last, so that it can be sent back.
            Ok(format!(
                "all of the comment was replaced. To put it back, send what it was, which is all that follows:\n{}",
                comment.body
            ))
        }
        _ => Err(bad(
            "nothing was changed: several of your comments have these words. Copy more of the one you mean",
        )),
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReportAbuse {
    /// Key. No card, page or file: the workspace
    card: Option<String>,
    /// Words copied from a comment on `card`
    comment: Option<String>,
    page: Option<String>,
    /// Id
    file: Option<String>,
    reason: String,
}

fn report_abuse(call: &Call, args: ReportAbuse) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let (what, id) = match (args.card, args.comment, args.page, args.file) {
        (None, None, None, None) => (What::Workspace, None),
        (None, None, None, Some(file)) => {
            let id = file.strip_prefix(attachments::SCHEME).unwrap_or(&file);
            (What::File, Some(id.to_owned()))
        }
        (None, None, Some(page), None) => (What::Page, Some(page)),
        (Some(card), None, None, None) => (What::Card, Some(card)),
        (Some(card), Some(words), None, None) => {
            let latest = request(Some(100), 100, None);
            let list = comments::list(app, actor, ws, &card, &latest)?.items;
            let meant = list
                .into_iter()
                .find(|comment| comment.body.contains(words.trim()));
            (
                What::Comment,
                Some(meant.ok_or(Error::NotFound("comment"))?.id),
            )
        }
        _ => {
            return Err(bad(
                "report one thing: a card, a comment on a card, a page or a file",
            ));
        }
    };
    let reason = args.reason;
    let receipt = reports::create(app, actor, ws, NewReport { what, id, reason })?;
    Ok(format!(
        "reported to whoever runs this server, with the reference {}. Nobody in the workspace is told: \
         tell your user, and go on with your work",
        receipt.reference
    ))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ClaimCard {
    card: Option<String>,
    /// If there are several, this or `board`
    project: Option<String>,
    label: Option<String>,
    board: Option<String>,
    /// 60 to 14400, default 900
    lease_seconds: Option<i64>,
}

fn claim_card(call: &Call, args: ClaimCard) -> Result<String> {
    let &Call {
        app, actor, me, ws, ..
    } = call;
    let claim = ClaimRequest {
        card: args.card,
        project: args.project,
        label: args.label,
        board: args.board,
        lease_seconds: args.lease_seconds,
    };
    let Some(card) = claims::claim(app, actor, ws, claim)? else {
        return Ok(
            "no card is ready for you. list_cards kind=todo shows what waits, and for what".into(),
        );
    };
    let comments = comments::list(app, actor, ws, &card.id, &request(None, 5, None))?;
    let mentions = mentions::of_card(app, actor, ws, &card.id, &request(None, 20, None))?;
    let whole = text::card(&card, &me.id, &comments, &mentions);
    let (notice, part) = text::cut(&whole, 0);
    let notice = notice.replace("for the rest, ", "for the rest, get_card ");
    Ok(notice + part)
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Action {
    Heartbeat,
    Complete,
    Release,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateClaim {
    card: String,
    action: Action,
    /// For heartbeat: a new lease, 60 to 14400. Default: as long as before
    lease_seconds: Option<i64>,
}

fn update_claim(call: &Call, args: UpdateClaim) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    if args.lease_seconds.is_some() && !matches!(args.action, Action::Heartbeat) {
        return Err(bad("lease_seconds goes with heartbeat only"));
    }
    let card = match args.action {
        Action::Heartbeat => {
            let claim = claims::heartbeat(app, actor, ws, &args.card, args.lease_seconds)?;
            return Ok(format!("still yours, {}", text::left(&claim)));
        }
        Action::Complete => claims::complete(app, actor, ws, &args.card)?,
        Action::Release => claims::release(app, actor, ws, &args.card)?,
    };
    Ok(text::card_changed(&card))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListPages {
    project: Option<String>,
    /// true: those outside the tree
    loose: Option<bool>,
    label: Option<String>,
    /// Only archived ones
    archived: Option<bool>,
    /// Up to 100 (500 of the tree), default 30 (200)
    limit: Option<usize>,
    cursor: Option<String>,
}

/// What an empty list of pages says: whether the wiki itself is empty, or only what was asked for.
fn no_pages(call: &Call) -> Result<&'static str> {
    let any = wiki::Filter::default();
    let page = request(Some(1), 1, None);
    let all = wiki::list(call.app, call.actor, call.ws, &any, &page)?;
    Ok(if all.items.is_empty() {
        "the wiki has no pages yet"
    } else {
        "no pages"
    })
}

fn list_pages(call: &Call, args: ListPages) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    if args.loose.is_some() || args.label.is_some() || args.archived.is_some() {
        let filter = wiki::Filter {
            project: args.project,
            place: args.loose.map(wiki_place),
            label: args.label,
            archived: args.archived.unwrap_or(false),
        };
        let fetch = |limit| {
            let page = request(Some(limit), limit, args.cursor.clone());
            wiki::list(app, actor, ws, &filter, &page)
        };
        let empty = no_pages(call)?;
        return text::list(limit(args.limit, 30), empty, fetch, || text::page_line);
    }
    let mut lines = Vec::new();
    text::tree(
        &wiki::tree_of(app, actor, ws, args.project.as_deref())?,
        0,
        &mut lines,
    );
    if lines.is_empty() {
        return Ok(no_pages(call)?.into());
    }
    let from: usize = match args.cursor {
        None => 0,
        Some(cursor) => cursor.parse().map_err(|_| bad("invalid cursor"))?,
    };
    let limit = args.limit.unwrap_or(200).clamp(1, 500);
    let (mut out, mut size, mut next) = (String::new(), 0, from);
    for line in lines.iter().skip(from).take(limit) {
        size += line.chars().count() + 1;
        if size > text::MAX {
            break;
        }
        writeln!(out, "{line}").unwrap();
        next += 1;
    }
    if next < lines.len() {
        write!(out, "more, of {}: cursor={next}", lines.len()).unwrap();
    }
    Ok(out.trim_end().to_owned())
}

fn wiki_place(loose: bool) -> wiki::Place {
    if loose {
        wiki::Place::Loose
    } else {
        wiki::Place::Wiki
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReadPage {
    page: String,
    /// Only the headings, with #anchors and sizes
    outline: Option<bool>,
    /// Only what is under this heading, by text or anchor
    section: Option<String>,
    /// This rev, not the current one
    version: Option<i64>,
    /// A diff from this rev up to `version`
    diff_from: Option<i64>,
    /// Only the pages that link to it
    backlinks: Option<bool>,
    /// Where a cut answer goes on
    offset: Option<usize>,
}

fn read_page(call: &Call, args: ReadPage) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let (page, offset) = (args.page.as_str(), args.offset);
    let outline = args.outline == Some(true);
    let views = [
        outline,
        args.section.is_some(),
        args.version.is_some() || args.diff_from.is_some(),
        args.backlinks == Some(true),
    ];
    if views.into_iter().filter(|asked| *asked).count() > 1 {
        return Err(bad(
            "give one of outline, section, backlinks and version or diff_from: the first three are \
             about the current version",
        ));
    }
    // A former slug still opens the page: say what it is called now.
    let now = wiki::get(app, actor, ws, page, View::Outline)?.info;
    let renamed = if now.slug == page || now.id == page {
        String::new()
    } else {
        format!("renamed: {page} is now {}\n", now.slug)
    };
    if args.backlinks == Some(true) {
        let links = whole(|request| wiki::backlinks(app, actor, ws, page, request))?;
        let head = format!("{renamed}pages that link to {}:", now.slug);
        return Ok(with_text(&head, &text::backlinks(&links), offset));
    }
    if let Some(from) = args.diff_from {
        let changes = wiki::compare(app, actor, ws, page, Some(from), args.version)?;
        let to = &changes.to.info;
        let mut head = format!(
            "{renamed}{} rev {from} → rev {}, current rev {}",
            now.slug, to.version, changes.current
        );
        if let Some(from) = &changes.from
            && from.info.title != to.title
        {
            write!(head, "\ntitle: {} → {}", from.info.title, to.title).unwrap();
        }
        let diff = changes.unified();
        let diff = if diff.is_empty() { "same text" } else { &diff };
        return Ok(with_text(&head, diff, offset));
    }
    if let Some(number) = args.version {
        let version = wiki::version(app, actor, ws, page, number)?;
        let head = renamed + &text::version(&now.slug, &version.info);
        return Ok(with_text(&head, &version.body, offset));
    }
    let view = match args.section {
        Some(section) => View::Section(section),
        None if outline => View::Outline,
        None => View::Full,
    };
    let read = wiki::get(app, actor, ws, page, view)?;
    let mut head = renamed + &text::page(&read.info);
    text::page_cards(&mut head, "cards", &read.cards);
    if !matches!(read.content, Content::Body(_)) {
        // The whole text says so itself.
        text::page_cards(&mut head, "mentions", &read.mentions);
    }
    if !read.attachments.is_empty() && !outline {
        head.push('\n');
        text::first_files(&mut head, &read.attachments);
        head.truncate(head.trim_end().len());
    }
    let body = match read.content {
        Content::Body(body) if body.is_empty() => "empty".into(),
        Content::Body(body) => body,
        Content::Outline(headings) => {
            let mut all = text::outline(&headings);
            if !read.attachments.is_empty() {
                all.truncate(all.trim_end().len());
                all.push('\n');
                text::files(&mut all, &read.attachments);
            }
            all
        }
        Content::Section(section) => {
            write!(head, "\nsection: {}", section.heading.heading).unwrap();
            section.body
        }
    };
    Ok(with_text(&head, &body, offset))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreatePage {
    /// One line, shown above the text: do not repeat it there
    title: String,
    /// Markdown
    body: String,
    /// Default: made from the title
    slug: Option<String>,
    labels: Option<Vec<String>>,
    /// If there are several, this or `parent`
    project: Option<String>,
    /// Slug of the page above it. Default: the top
    parent: Option<String>,
    /// Among its siblings, from 0. Default: last
    position: Option<usize>,
    /// A report or note outside the tree
    loose: Option<bool>,
    /// Key of the card it is about
    card: Option<String>,
}

fn create_page(call: &Call, args: CreatePage) -> Result<String> {
    // A title of nothing but emoji, say.
    let nameless = args.slug.is_none() && slugify(&args.title).is_empty();
    let new = NewPage {
        title: args.title,
        body: args.body,
        slug: args.slug,
        labels: args.labels.unwrap_or_default(),
        place: wiki_place(args.loose.unwrap_or(false)),
        project: args.project,
        parent: args.parent,
        position: args.position,
        card: args.card,
    };
    let page = wiki::create(call.app, call.actor, call.ws, new)?;
    let mut out = text::page(&page);
    if nameless {
        out.push_str(
            "\nnothing in the title can be in an address: give the page one with organize_page slug",
        );
    }
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReplaceText {
    /// Text that is in the page exactly once
    old: String,
    new: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SectionText {
    /// Its text or anchor. The heading itself stays
    heading: String,
    /// Replaces all that is under it, subsections included
    body: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EditPage {
    page: String,
    /// The rev you read
    base_version: i64,
    /// What changed and why, in a line
    summary: Option<String>,
    title: Option<String>,
    append: Option<String>,
    replace: Option<ReplaceText>,
    section: Option<SectionText>,
    /// Replaces the whole text
    body: Option<String>,
    /// Brings back this rev. No other change with it
    restore: Option<i64>,
}

fn edit_page(call: &Call, args: EditPage) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let page = match args.restore {
        Some(version) => {
            if args.title.is_some()
                || args.append.is_some()
                || args.replace.is_some()
                || args.section.is_some()
                || args.body.is_some()
            {
                return Err(bad("restore brings back a whole version: it goes alone"));
            }
            let how = Restore {
                base_version: args.base_version,
                summary: args.summary,
            };
            wiki::restore(app, actor, ws, &args.page, version, how)?
        }
        None => {
            let edit = Edit {
                base_version: args.base_version,
                summary: args.summary,
                title: args.title,
                body: args.body,
                append: args.append,
                replace: args.replace.map(|text| Replace {
                    old: text.old,
                    new: text.new,
                }),
                section: args.section.map(|text| NewSection {
                    heading: text.heading,
                    body: text.body,
                }),
            };
            wiki::edit(app, actor, ws, &args.page, edit)?
        }
    };
    Ok(text::page(&page))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OrganizePage {
    page: String,
    /// Move it under this page, with what is under it; "" for the top
    parent: Option<String>,
    /// Move it to the top of its tree
    project: Option<String>,
    /// Place among its siblings, from 0
    position: Option<usize>,
    /// Move it out of the tree, or back in
    loose: Option<bool>,
    /// With every page under it; false brings them back
    archived: Option<bool>,
    /// The old one keeps working
    slug: Option<String>,
    /// Replaces them all
    labels: Option<Vec<String>>,
}

fn organize_page(call: &Call, args: OrganizePage) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let page = args.page.as_str();
    let moves = args.parent.is_some()
        || args.project.is_some()
        || args.position.is_some()
        || args.loose.is_some();
    let page = match (moves, args.archived, args.slug, args.labels) {
        (true, None, None, None) => {
            let (place, parent) = match args.parent {
                Some(parent) => (
                    wiki_place(args.loose.unwrap_or(false)),
                    Some(parent).filter(|parent| !parent.is_empty()),
                ),
                // Without a parent it stays under the one it has, unless it changes place.
                None => {
                    let now = wiki::get(app, actor, ws, page, View::Outline)?.info;
                    let place = args.loose.map_or(now.place, wiki_place);
                    // To the project where it is, it stays where it is there.
                    let here = args
                        .project
                        .as_ref()
                        .is_none_or(|to| [&now.project.id, &now.project.slug].contains(&to));
                    (place, now.parent.filter(|_| place == now.place && here))
                }
            };
            let to = Move {
                place,
                project: args.project,
                parent,
                position: args.position,
            };
            wiki::move_to(app, actor, ws, page, to)?
        }
        (false, Some(true), None, None) => wiki::archive(app, actor, ws, page)?,
        (false, Some(false), None, None) => wiki::unarchive(app, actor, ws, page)?,
        (false, None, Some(slug), None) => wiki::rename(app, actor, ws, page, &slug)?,
        (false, None, None, Some(labels)) => wiki::set_labels(app, actor, ws, page, &labels)?,
        _ => {
            return Err(bad(
                "nothing was changed: give one of a move (parent, project, position, loose), archived, slug \
                 and labels",
            ));
        }
    };
    Ok(text::page(&page))
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum BoardAction {
    CreateBoard,
    RenameBoard,
    ArchiveBoard,
    RestoreBoard,
    MoveBoard,
    CreateColumn,
    RenameColumn,
    MoveColumn,
    DeleteColumn,
    CreateProject,
    RenameProject,
    ArchiveProject,
    RestoreProject,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OrganizeBoard {
    action: BoardAction,
    /// Its name. For columns, default: the only board
    board: Option<String>,
    /// The one meant, or where the board goes
    project: Option<String>,
    /// Of a project: its new slug
    slug: Option<String>,
    /// For create_project
    card_prefix: Option<String>,
    column: Option<String>,
    name: Option<String>,
    /// For create_column. It never changes
    kind: Option<Kind>,
    /// Of a column: "top" (first), "bottom" (last), "before Done", "after Done"
    place: Option<String>,
}

fn organize_board(call: &Call, args: OrganizeBoard) -> Result<String> {
    use BoardAction::*;
    let &Call { app, actor, ws, .. } = call;
    let place = args.place.as_deref().map(place).transpose()?;
    let named = |board: Option<String>| board.ok_or_else(|| bad("which one? Give board"));
    // A name may be of a board in each project.
    let id_in = |project: Option<String>, board: String| match project {
        None => Ok(board),
        Some(project) => {
            boards::get_in(app, actor, ws, Some(&project), Some(&board)).map(|board| board.id)
        }
    };
    let on_board = |project: Option<String>, board: Option<String>| match board {
        Some(board) => id_in(project, board),
        None => only_board(call, project),
    };
    let (action, project) = (args.action, args.project);
    if args.card_prefix.is_some() && !matches!(action, CreateProject) {
        return Err(takes(action));
    }
    if let (
        CreateProject | RenameProject | ArchiveProject | RestoreProject,
        None,
        None,
        None,
        None,
    ) = (action, &args.board, &args.column, args.kind, &place)
    {
        let project = match (action, project, args.name, args.slug) {
            (CreateProject, None, Some(name), slug) => {
                let new = NewProject {
                    name,
                    slug,
                    card_prefix: args.card_prefix,
                };
                Some(projects::create(app, actor, ws, new)?)
            }
            (RenameProject, Some(project), name, slug) if name.is_some() || slug.is_some() => {
                let patch = ProjectPatch {
                    name,
                    slug,
                    archived: None,
                };
                Some(projects::update(app, actor, ws, &project, patch)?)
            }
            (ArchiveProject | RestoreProject, Some(project), None, None) => {
                let patch = ProjectPatch {
                    archived: Some(matches!(action, ArchiveProject)),
                    ..ProjectPatch::default()
                };
                Some(projects::update(app, actor, ws, &project, patch)?)
            }
            _ => None,
        };
        return project
            .map(|project| text::project(&project))
            .ok_or_else(|| takes(action));
    }
    if args.slug.is_some() {
        return Err(takes(action));
    }
    // Each action with exactly what it takes, so that nothing given is ignored.
    let board = match (action, args.column, args.name, args.kind, place) {
        (CreateBoard, None, Some(name), None, None) => {
            if args.board.is_some() {
                return Err(bad("create_board takes the new board's name in `name`"));
            }
            let new = NewBoard { name, project };
            return Ok(text::board(&boards::create(app, actor, ws, new)?));
        }
        (RenameBoard, None, Some(name), None, None) => {
            let board = id_in(project, named(args.board)?)?;
            return Ok(text::board(&boards::rename(app, actor, ws, &board, &name)?));
        }
        (ArchiveBoard | RestoreBoard, None, None, None, None) => {
            let board = id_in(project, named(args.board)?)?;
            let archived = matches!(action, ArchiveBoard);
            let board = boards::set_archived(app, actor, ws, &board, archived)?;
            return Ok(text::board(&board));
        }
        (MoveBoard, None, name, None, None) if project.is_some() => {
            let (board, project) = (named(args.board)?, project.unwrap_or_default());
            let board = boards::move_to(app, actor, ws, &board, &project, name.as_deref())?;
            return Ok(text::board(&board));
        }
        (CreateColumn, None, Some(name), Some(kind), place) => {
            let board = on_board(project, args.board)?;
            let new = NewColumn { name, kind, place };
            boards::create_column(app, actor, ws, &board, new)?;
            board
        }
        (RenameColumn, Some(column), Some(name), None, None) => {
            let board = on_board(project, args.board)?;
            let patch = ColumnPatch {
                name: Some(name),
                place: None,
            };
            boards::update_column(app, actor, ws, &board, &column, patch)?;
            board
        }
        (MoveColumn, Some(column), None, None, Some(place)) => {
            let board = on_board(project, args.board)?;
            let patch = ColumnPatch {
                name: None,
                place: Some(place),
            };
            boards::update_column(app, actor, ws, &board, &column, patch)?;
            board
        }
        (DeleteColumn, Some(column), None, None, None) => {
            let board = on_board(project, args.board)?;
            boards::delete_column(app, actor, ws, &board, &column)?;
            board
        }
        _ => return Err(takes(action)),
    };
    Ok(text::board(&boards::get(app, actor, ws, Some(&board))?))
}

fn takes(action: BoardAction) -> Error {
    use BoardAction::*;
    let takes = match action {
        CreateBoard => "create_board takes name, project?",
        RenameBoard => "rename_board takes board, name, project?",
        ArchiveBoard => "archive_board takes board, project?",
        RestoreBoard => "restore_board takes board, project?",
        MoveBoard => "move_board takes board, project (where it goes), name? (a new one)",
        CreateColumn => "create_column takes name, kind, place?, board?, project?",
        RenameColumn => "rename_column takes column, name, board?, project?",
        MoveColumn => "move_column takes column, place, board?, project?",
        DeleteColumn => "delete_column takes column, board?, project?",
        CreateProject => "create_project takes name, slug?, card_prefix?",
        RenameProject => "rename_project takes project, and name, slug or both",
        ArchiveProject => "archive_project takes project",
        RestoreProject => "restore_project takes project",
    };
    bad(&format!("nothing was changed. {takes}, and nothing else"))
}

/// For a call that names none.
fn only_board(call: &Call, project: Option<String>) -> Result<String> {
    let which = boards::Which {
        project,
        archived: false,
    };
    let list = boards::list(
        call.app,
        call.actor,
        call.ws,
        which,
        &request(None, 20, None),
    )?;
    match &list.items[..] {
        [board] => Ok(board.id.clone()),
        boards => {
            let names: Vec<String> = boards
                .iter()
                .map(|board| board.name.clone() + &text::in_project(&board.project))
                .collect();
            Err(bad(&format!(
                "which board? Give board: {}",
                names.join(", ")
            )))
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ViewFile {
    file: String,
    offset: Option<usize>,
}

fn view_file(call: &Call, args: ViewFile) -> Result<Answer> {
    let &Call { app, actor, ws, .. } = call;
    let id = args.file.strip_prefix(attachments::SCHEME);
    let found = attachments::get(app, actor, ws, id.unwrap_or(&args.file))?;
    let id = &found.file.id;
    let on = found.card.as_ref().or(found.page.as_ref());
    let (by, at) = (&found.author.name, text::time(found.created_at));
    let mut head = format!(
        "{}\non {}, {by} {at}",
        text::file(&found.file),
        on.map_or("?", String::as_str)
    );
    if found.file.is_image() {
        if let Some((kind, bytes)) =
            content::for_model(attachments::content(app, actor, ws, id, None)?)?
        {
            return Ok(Answer::Image {
                text: head,
                kind,
                bytes,
            });
        }
        head += "\ntoo large to be shown here";
    } else if kinds::is_text(&found.file.kind) {
        let bytes = attachments::content(app, actor, ws, id, None)?;
        let text = kinds::decode(&bytes).unwrap_or_else(|| String::from_utf8_lossy(&bytes));
        return Ok(with_text(&head, &text, args.offset).into());
    }
    write!(
        head,
        "\nto have it on your disk: `feedme attachment get {id}`, or GET \
         {}/api/v1/workspaces/{ws}/attachments/{id}/content with your token",
        call.base
    )
    .unwrap();
    Ok(head.into())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AttachFile {
    card: Option<String>,
    page: Option<String>,
    /// Id of a file to remove instead
    remove: Option<String>,
}

fn attach_file(call: &Call, args: AttachFile) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let owner = match (args.card, args.page, args.remove) {
        (Some(card), None, None) => Owner::Card(card),
        (None, Some(page), None) => Owner::Page(page),
        (None, None, Some(id)) => {
            let id = id.strip_prefix(attachments::SCHEME).unwrap_or(&id);
            attachments::remove(app, actor, ws, id)?;
            return Ok("removed".into());
        }
        _ => return Err(bad("give one of card, page and remove")),
    };
    attachments::check(app, actor, ws, &owner, 0)?;
    let path = app.upload_addresses().give(Address {
        credential: call.credential.clone(),
        ws: ws.to_owned(),
        owner,
    })?;
    Ok(format!(
        "run this in your shell for each file, up to {} MB, in the next {} minutes. It answers with \
         the file's id:\ncurl -sS -T 'FILE' {}{path}\nkeep the / at the end, and the address to \
         yourself",
        app.config().max_file / (1024 * 1024),
        upload::MINUTES,
        call.base
    ))
}

// ---- Canvases ----

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReadCanvas {
    /// Slug
    canvas: Option<String>,
    /// Id
    frame: Option<String>,
    /// Its code too
    body: Option<bool>,
    /// This rev's code
    version: Option<i64>,
    project: Option<String>,
    /// Only archived ones
    archived: Option<bool>,
    cursor: Option<String>,
    /// Where a cut answer goes on
    offset: Option<usize>,
}

fn read_canvas(call: &Call, args: ReadCanvas) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let (project, archived) = (args.project, args.archived);
    let of_a_frame = args.body.is_some() || args.version.is_some() || args.offset.is_some();
    let Some(frame) = args.frame else {
        if of_a_frame {
            return Err(bad("body, version and offset go with frame"));
        }
        let archived = archived.unwrap_or(false);
        let page = |limit| request(Some(limit), limit, args.cursor.clone());
        let Some(slug) = args.canvas else {
            let filter = canvas::Filter { project, archived };
            let fetch = |limit| canvas::list(app, actor, ws, &filter, &page(limit));
            return text::list(50, "no canvases", fetch, || text::canvas);
        };
        if project.is_some() {
            return Err(bad("project goes with neither canvas nor frame"));
        }
        let mut out = String::new();
        text::canvas(&canvas::get(app, actor, ws, &slug)?, &mut out);
        out.push('\n');
        let fetch = |limit| frames::list(app, actor, ws, &slug, archived, &page(limit));
        return Ok(out + &text::list(100, "no frames", fetch, || text::frame_line)?);
    };
    if args.canvas.is_some() || project.is_some() || archived.is_some() {
        return Err(bad("frame goes without canvas, project and archived"));
    }
    if let Some(number) = args.version {
        if args.cursor.is_some() {
            return Err(bad(
                "cursor is of the comments, and version shows the code alone",
            ));
        }
        let now = frames::get(app, actor, ws, &frame, false)?.frame;
        let version = versions::version(app, actor, ws, &frame, number)?;
        let head = text::frame_version(&now, &version.info);
        return Ok(with_text(&head, &version.body, args.offset));
    }
    let only_comments = args.cursor.is_some();
    let page = request(None, 20, args.cursor);
    let comments = frame_comments::list(app, actor, ws, &frame, Some(CommentState::Open), &page)?;
    let threads = text::threads(&comments);
    let whole = if only_comments {
        threads
    } else {
        let read = frames::get(app, actor, ws, &frame, args.body == Some(true))?;
        let mut whole = text::frame(&read.frame);
        text::page_cards(&mut whole, "cards", &read.cards);
        if !comments.items.is_empty() {
            write!(whole, "\nopen comments, oldest first:\n{threads}").unwrap();
        }
        // Last, and as it is, so that it can be copied into `replace`.
        if let Some(body) = &read.body {
            write!(whole, "\n\ncode, to the end:\n{body}").unwrap();
        }
        whole
    };
    let (notice, part) = text::cut(&whole, args.offset.unwrap_or(0));
    Ok(notice + part)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PublishFrame {
    /// Slug
    canvas: Option<String>,
    /// Id
    frame: Option<String>,
    title: Option<String>,
    /// Default: html
    kind: Option<FrameKind>,
    /// The whole document
    body: Option<String>,
    replace: Option<ReplaceText>,
    /// Brings back this rev
    restore: Option<i64>,
    /// The rev you read
    base_version: Option<i64>,
    /// What changed and why, in a line
    summary: Option<String>,
    /// Default: 1280
    width: Option<i64>,
    /// Default: 800
    height: Option<i64>,
    /// Key of the card it is about
    card: Option<String>,
}

fn publish_frame(call: &Call, args: PublishFrame) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let frame = match (args.canvas, args.frame) {
        (Some(canvas), None) => {
            let (Some(title), Some(body), None, None, None) = (
                args.title,
                args.body,
                args.replace,
                args.restore,
                args.base_version,
            ) else {
                return Err(bad(
                    "a new frame takes canvas, title and body, and not replace, restore or base_version",
                ));
            };
            let new = NewFrame {
                title,
                kind: args.kind.unwrap_or_default(),
                body,
                width: args.width,
                height: args.height,
                summary: args.summary,
                card: args.card,
                // Beside the others. organize_canvas moves it.
                ..NewFrame::default()
            };
            frames::create(app, actor, ws, &canvas, new)?
        }
        (None, Some(frame)) => {
            let only_new = args.title.is_some()
                || args.kind.is_some()
                || args.card.is_some()
                || args.width.is_some()
                || args.height.is_some();
            if only_new {
                return Err(bad(
                    "nothing was published: with `frame`, title, place, size and card change with \
                     organize_canvas, and kind never",
                ));
            }
            let base_version = args
                .base_version
                .ok_or_else(|| bad("give base_version, the rev you read"))?;
            let summary = args.summary;
            match (args.restore, args.body, args.replace) {
                (Some(version), None, None) => {
                    let how = Restore {
                        base_version,
                        summary,
                    };
                    versions::restore(app, actor, ws, &frame, version, how)?
                }
                (None, body, replace) if body.is_some() != replace.is_some() => {
                    let new = Publish {
                        base_version,
                        body,
                        replace: replace.map(|text| Replace {
                            old: text.old,
                            new: text.new,
                        }),
                        summary,
                    };
                    versions::publish(app, actor, ws, &frame, new)?
                }
                _ => return Err(bad("give one of body, replace and restore")),
            }
        }
        _ => {
            return Err(bad(
                "give canvas, for a new frame, or frame, for a new rev of one",
            ));
        }
    };
    Ok(text::frame(&frame))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CommentOnFrame {
    /// Id
    frame: String,
    /// Id
    comment: Option<String>,
    /// Markdown
    body: Option<String>,
    /// false opens it again
    resolved: Option<bool>,
    /// Of a point: fraction of the width, 0 to 1
    x: Option<f64>,
    /// Of the height
    y: Option<f64>,
}

fn comment_on_frame(call: &Call, args: CommentOnFrame) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let frame = args.frame.as_str();
    if args.comment.is_some() && (args.x.is_some() || args.y.is_some()) {
        return Err(bad("x and y are of a new comment, without `comment`"));
    }
    let (thread, done) = match (args.comment, args.body, args.resolved) {
        (reply_to, Some(body), resolved @ (None | Some(true)))
            if reply_to.is_some() || resolved.is_none() =>
        {
            let done = match (&reply_to, resolved) {
                (None, _) => "commented",
                (_, None) => "replied",
                _ => "replied and resolved",
            };
            let new = NewComment {
                body,
                x: args.x,
                y: args.y,
                reply_to,
                resolve: resolved.is_some(),
                ..NewComment::default()
            };
            (frame_comments::create(app, actor, ws, frame, new)?, done)
        }
        (Some(comment), None, Some(resolved)) => {
            let patch = CommentPatch {
                body: None,
                resolved: Some(resolved),
            };
            let done = if resolved { "resolved" } else { "open again" };
            (
                frame_comments::update(app, actor, ws, frame, &comment, patch)?,
                done,
            )
        }
        _ => {
            return Err(bad(
                "nothing was changed: give body for a comment; comment with body, resolved=true or both; or comment \
                 with resolved=false",
            ));
        }
    };
    Ok(format!(
        "{done}: {} (comment {})",
        thread.comment.id, thread.number
    ))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OrganizeCanvas {
    /// Slug
    canvas: Option<String>,
    /// Id
    frame: Option<String>,
    name: Option<String>,
    slug: Option<String>,
    project: Option<String>,
    title: Option<String>,
    x: Option<i64>,
    y: Option<i64>,
    width: Option<i64>,
    height: Option<i64>,
    /// Key
    link_card: Option<String>,
    unlink_card: Option<String>,
    /// false brings it back
    archived: Option<bool>,
}

fn organize_canvas(call: &Call, args: OrganizeCanvas) -> Result<String> {
    let &Call { app, actor, ws, .. } = call;
    let patch = FramePatch {
        title: args.title,
        x: args.x,
        y: args.y,
        width: args.width,
        height: args.height,
        archived: args.archived,
    };
    let places = [patch.x, patch.y, patch.width, patch.height] != [None; 4];
    let changes = patch.title.is_some() || places || patch.archived.is_some();
    let links = args.link_card.is_some() || args.unlink_card.is_some();
    let of_a_canvas = args.name.is_some() || args.slug.is_some() || args.project.is_some();
    let nothing = |what| Err(bad(what));
    let Some(frame) = args.frame else {
        if patch.title.is_some() || places || links {
            return nothing(
                "nothing was changed: title, place, size and cards are of a frame: give `frame`",
            );
        }
        let canvas = match (args.canvas, args.name, args.project) {
            (None, Some(name), project) if args.archived.is_none() => {
                let new = NewCanvas {
                    name,
                    slug: args.slug,
                    project,
                };
                canvas::create(app, actor, ws, new)?
            }
            (Some(canvas), name, None) => {
                let patch = CanvasPatch {
                    name,
                    slug: args.slug,
                    archived: args.archived,
                };
                canvas::update(app, actor, ws, &canvas, patch)?
            }
            _ => {
                return nothing(
                    "nothing was changed: give name, and project if there are several, for a new canvas; or canvas, and \
                     name, slug or archived",
                );
            }
        };
        let mut out = String::new();
        text::canvas(&canvas, &mut out);
        return Ok(out);
    };
    if args.canvas.is_some() || of_a_canvas {
        return nothing("nothing was changed: frame goes without canvas, name, slug and project");
    }
    match (args.link_card, args.unlink_card) {
        (None, None) => Ok(text::frame(&frames::update(app, actor, ws, &frame, patch)?)),
        (Some(card), None) if !changes => {
            let card = card_frames::link(app, actor, ws, &card, &frame)?;
            Ok(format!("linked to {}", card.key))
        }
        (None, Some(card)) if !changes => {
            let card = card_frames::unlink(app, actor, ws, &card, &frame)?;
            Ok(format!("unlinked from {}", card.key))
        }
        _ => {
            nothing("nothing was changed: link_card and unlink_card each go in a call of their own")
        }
    }
}
