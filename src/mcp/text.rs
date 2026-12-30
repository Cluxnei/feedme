//! The answers, in text: about half the tokens of the same thing in JSON.
//!
//! What people and agents wrote goes last, or indented, so that it cannot pass for what feedme says.

use std::fmt::Write;

use serde_json::Value;

use crate::Result;
use crate::page::Page;
use crate::service::agents::Agent;
use crate::service::attachments::{self, FileRef, SCHEME};
use crate::service::board::Priority;
use crate::service::board::boards::Board;
use crate::service::board::cards::{Card, Link};
use crate::service::board::claims::Claim;
use crate::service::board::comments::Comment;
use crate::service::board::mentions::Mention;
use crate::service::canvas::Canvas;
use crate::service::canvas::comments::{Comment as FrameComment, Thread};
use crate::service::canvas::frames::Frame;
use crate::service::canvas::versions::VersionInfo as FrameVersion;
use crate::service::events::Event;
use crate::service::members::Member;
use crate::service::projects::{Project, ProjectRef};
use crate::service::usage::{Allowance, Standing};
use crate::service::wiki::{PageInfo, PageRef, TreeNode, VersionInfo, text::Heading};
use crate::time::Timestamp;

/// The most characters of an answer's text, some 4000 tokens: clients warn about or refuse more than
/// a few times that.
pub const MAX: usize = 16_000;

/// `2026-12-22 14:03`
pub fn time(at: Timestamp) -> String {
    let text = at.rfc3339();
    text.get(..16).unwrap_or(&text).replace('T', " ")
}

/// What is left of a claim, for a reader without a clock.
pub fn left(claim: &Claim) -> String {
    let seconds = (claim.expires_at.0 - Timestamp::now().0).max(0) / 1000;
    match seconds {
        0..120 => format!("{seconds} s left"),
        _ => format!("{} min left", seconds / 60),
    }
}

/// The part of `text` from the character `offset` on, up to `MAX` characters and to the end of a line
/// if there is one near, and a notice of what is missing. Empty if nothing is.
pub fn cut(text: &str, offset: usize) -> (String, &str) {
    let byte = |chars: usize| {
        text.char_indices()
            .nth(chars)
            .map_or(text.len(), |(at, _)| at)
    };
    let start = byte(offset);
    let mut end = byte(offset.saturating_add(MAX));
    if end < text.len()
        && let Some(line) = text[start..end].rfind('\n')
        && line > (end - start) / 2
    {
        end = start + line + 1;
    }
    let part = &text[start..end];
    if part.len() == text.len() {
        return (String::new(), part);
    }
    let total = text.chars().count();
    let next = offset.min(total) + part.chars().count();
    let mut notice = format!("cut: characters {} to {next} of {total}", offset.min(total));
    if next < total {
        write!(notice, "; for the rest, offset={next}").unwrap();
    }
    notice.push('\n');
    (notice, part)
}

/// A line for each item, and the cursor of what comes after. `fetch` gets a page of up to so many
/// items: when they take more than `MAX` characters it is asked again, for as many as fit, since only
/// it can make a cursor.
pub fn list<T, F: FnMut(&T, &mut String)>(
    mut limit: usize,
    empty: &str,
    fetch: impl Fn(usize) -> Result<Page<T>>,
    line: impl Fn() -> F,
) -> Result<String> {
    loop {
        let page = fetch(limit)?;
        let (mut out, mut size, mut fit) = (String::new(), 0, 0);
        let mut line = line();
        for item in &page.items {
            let start = out.len();
            line(item, &mut out);
            out.push('\n');
            size += out[start..].chars().count();
            if size > MAX {
                break;
            }
            fit += 1;
        }
        // One item is always let through, or there would be no way past it. None comes near `MAX`.
        if fit < page.items.len() && limit > 1 {
            limit = fit.clamp(1, limit - 1);
            continue;
        }
        if page.items.is_empty() {
            out.push_str(empty);
        }
        if let Some(cursor) = &page.next_cursor {
            write!(out, "more: cursor={cursor}").unwrap();
        }
        return Ok(out.trim_end().to_owned());
    }
}

/// The first `max` characters, and `…` if there are more.
pub fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn labels(out: &mut String, labels: &[String]) {
    if !labels.is_empty() {
        write!(out, " [{}]", labels.join(", ")).unwrap();
    }
}

fn priority(priority: Priority) -> &'static str {
    match priority {
        Priority::None => "",
        Priority::Low => " low",
        Priority::Medium => " medium",
        Priority::High => " high",
        Priority::Urgent => " urgent",
    }
}

pub fn column(card: &Card) -> String {
    let (column, board) = (&card.column, &card.board);
    format!(
        "{} / {} ({}){}",
        board.name,
        column.name,
        column.kind.as_str(),
        in_project(&card.project)
    )
}

/// What the caller may still do: on one line what it can send now, on another the space for files.
pub fn standing(standing: &Standing) -> String {
    let words = |mine: Allowance, all: Allowance, what: &str| {
        let Allowance { per_minute, left } = mine.tighter(all);
        match (left, per_minute) {
            (Some(left), Some(more)) => format!("{left} {what} (and {more} more a minute)"),
            _ => format!("any number of {what}"),
        }
    };
    let (own, all, files) = (&standing.own, &standing.workspace, &standing.files);
    let mb = attachments::megabytes;
    format!(
        "limits: {}, {} now; files take {} of {} MB, up to {} MB each\n",
        words(own.requests, all.requests, "calls"),
        words(own.writes, all.writes, "changes"),
        mb(files.used),
        mb(files.max_total),
        mb(files.max_file),
    )
}

/// The people of a workspace, then its agents, each on a line. An assignee is named as here.
pub fn everyone(members: &[Member], agents: &[Agent]) -> String {
    let mut out = String::from("people:\n");
    for member in members {
        let (name, role) = (&member.username, member.role.as_str());
        writeln!(out, "  {name} ({role}) — {}", member.display_name).unwrap();
    }
    out.push_str("agents:\n");
    for agent in agents.iter().filter(|agent| agent.deactivated_at.is_none()) {
        let seen = agent.last_seen_at.map_or("never connected".into(), |at| {
            format!("last seen {}", time(at))
        });
        writeln!(out, "  {} ({}), {seen}", agent.name, agent.role.as_str()).unwrap();
    }
    out
}

pub fn backlinks(pages: &[PageRef]) -> String {
    if pages.is_empty() {
        return "none".into();
    }
    let lines = pages
        .iter()
        .map(|page| format!("  {} — {}\n", page.slug, page.title));
    lines.collect()
}

/// ` in site`, where there are several projects.
pub fn in_project(project: &ProjectRef) -> String {
    let told = project.told().map(|slug| format!(" in {slug}"));
    told.unwrap_or_default()
}

/// One line: `project site — Site, cards SITE-…`
pub fn project(project: &Project) -> String {
    let archived = match project.archived_at {
        Some(_) => " (archived)",
        None => "",
    };
    let (slug, prefix) = (&project.slug, &project.card_prefix);
    format!(
        "project {slug}{archived} — {}, cards {prefix}-…",
        project.name
    )
}

/// One line: `Board: To do (todo) 3 | …`
pub fn board(board: &Board) -> String {
    let columns = board.columns.iter().map(|column| {
        let (name, kind, cards) = (&column.name, column.kind.as_str(), column.cards);
        format!("{name} ({kind}) {cards}")
    });
    let columns = columns.collect::<Vec<_>>().join(" | ");
    let archived = match board.archived_at {
        Some(_) => " (archived)",
        None => "",
    };
    let project = in_project(&board.project);
    format!("{}{project}{archived}: {columns}", board.name)
}

/// One line: `FM-12 rev 3 high ready [api] @ana — Limit login attempts`
pub fn card_line(card: &Card, out: &mut String) {
    write!(
        out,
        "{} rev {}{}",
        card.key,
        card.version,
        priority(card.priority)
    )
    .unwrap();
    if card.archived_at.is_some() {
        out.push_str(" archived");
    }
    if card.ready && card.claim.is_none() {
        out.push_str(" ready");
    }
    labels(out, &card.labels);
    if let Some(assignee) = &card.assignee {
        write!(out, " @{}", assignee.name).unwrap();
    }
    if let Some(claim) = &card.claim {
        write!(out, " claimed by {}", claim.agent.name).unwrap();
    }
    let blockers: Vec<&str> = card.pending_blockers().map(|link| &*link.key).collect();
    if !blockers.is_empty() {
        let shown = &blockers[..blockers.len().min(20)];
        write!(out, " blocked by {}", shown.join(", ")).unwrap();
        if shown.len() < blockers.len() {
            write!(out, " and {} more", blockers.len() - shown.len()).unwrap();
        }
    }
    write!(out, " — {}", card.title).unwrap();
}

/// A card alone, after a change to it.
pub fn card_changed(card: &Card) -> String {
    let mut out = String::new();
    card_line(card, &mut out);
    write!(out, "\nin {}", column(card)).unwrap();
    out
}

fn links(out: &mut String, title: &str, links: &[Link]) {
    if links.is_empty() {
        return;
    }
    writeln!(out, "{title}:").unwrap();
    for link in links {
        let state = if link.done { "done" } else { "not done" };
        writeln!(out, "  {} ({state}) {}", link.key, link.title).unwrap();
    }
}

/// One line: `0197… image/png 1280x720, 340 KB — login.png`
pub fn file(file: &FileRef) -> String {
    let size = match (file.width, file.height) {
        (Some(width), Some(height)) => format!(" {width}x{height}"),
        _ => String::new(),
    };
    let kb = (file.size + 1023) / 1024;
    // Before the name, which people wrote and which comes last.
    let mut marks = String::new();
    if !file.marks.is_empty() {
        marks = format!(", marked {}", file.marks.join(" "));
    }
    if let Some(why) = file.withheld {
        marks += &format!(", withheld: {}", why.as_str());
    }
    format!(
        "{} {}{size}, {kb} KB{marks} — {}",
        file.id, file.kind, file.name
    )
}

/// The files of a card or a page, if any, each on a line.
pub fn files(out: &mut String, files: &[FileRef]) {
    if files.is_empty() {
        return;
    }
    out.push_str("files (view_file shows one):\n");
    for file in files {
        writeln!(out, "  {}", self::file(file)).unwrap();
    }
}

/// The first files of a page, and how to see the rest: they come before its text, which they must not hide.
pub fn first_files(out: &mut String, files: &[FileRef]) {
    const SHOWN: usize = 10;
    self::files(out, &files[..files.len().min(SHOWN)]);
    if files.len() > SHOWN {
        let more = files.len() - SHOWN;
        writeln!(out, "  and {more} more: outline=true lists them all").unwrap();
    }
}

/// A file that was just attached, and how to put it in a text.
pub fn attached(file: &FileRef) -> String {
    let mark = if file.is_image() { "!" } else { "" };
    format!(
        "attached {}\nin a comment, description or page: {mark}[text]({SCHEME}{})",
        self::file(file),
        file.id
    )
}

/// What people wrote, its lines indented, so that none of them passes for the frame around it.
fn quoted(out: &mut String, text: &str) {
    for line in text.lines() {
        writeln!(out, "  {line}").unwrap();
    }
}

/// One line: `mentioned in: FM-9, page api-auth`. By the names that open them: their titles are a call away.
fn mentioned_in(out: &mut String, card: &Card, mentions: &Page<Mention>) {
    if mentions.items.is_empty() {
        return;
    }
    let places = mentions.items.iter().map(|mention| match mention {
        Mention::Card { card, .. } => card.key.clone(),
        Mention::Page(page) => format!("page {}", page.slug),
        Mention::Frame { frame, .. } => format!("frame {}", frame.id),
    });
    let places = places.collect::<Vec<_>>().join(", ");
    write!(out, "mentioned in: {places}").unwrap();
    if mentions.next_cursor.is_some() {
        write!(out, " and more: search {}", card.key).unwrap();
    }
    out.push('\n');
}

/// Everything about a card: first what it is and its description, then what can be long without anyone
/// meaning it to. An answer is cut at the end, so nothing of that hides the task.
pub fn card(card: &Card, me: &str, comments: &Page<Comment>, mentions: &Page<Mention>) -> String {
    let mut out = String::new();
    card_line(card, &mut out);
    writeln!(
        out,
        "\nin {}, updated {}",
        column(card),
        time(card.updated_at)
    )
    .unwrap();
    if let Some(claim) = &card.claim {
        let you = if claim.agent.id == me { " (you)" } else { "" };
        writeln!(out, "claim: {}{you}, {}", claim.agent.name, left(claim)).unwrap();
    } else if let Some(claim) = &card.expired_claim {
        let at = time(claim.expires_at);
        writeln!(out, "claim: none, {}'s expired {at}", claim.agent.name).unwrap();
    }
    let mentioned = mentions.items.len();
    let below: Vec<String> = [
        (card.blocked_by.len(), "blocked by"),
        (card.blocks.len(), "blocks"),
        (card.pages.len(), "pages"),
        (card.frames.len(), "frames"),
        (mentioned, "mentioned in"),
        (card.attachments.len(), "files"),
        (card.comments as usize, "comments"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, what)| {
        // Only the first mentions are loaded.
        let more = what == "mentioned in" && mentions.next_cursor.is_some();
        format!("{what} {count}{}", if more { "+" } else { "" })
    })
    .collect();
    if !below.is_empty() {
        writeln!(out, "after the description: {}", below.join(", ")).unwrap();
    }
    if card.description.is_empty() {
        out.push_str("no description\n");
    } else {
        out.push_str("description");
        if let Some(by) = &card.description_by {
            write!(out, ", by {} ({})", by.name, by.kind).unwrap();
        }
        if let Some(at) = card.description_at {
            write!(out, " {}", time(at)).unwrap();
        }
        out.push_str(", each line indented by two spaces here:\n");
        quoted(&mut out, &card.description);
    }
    links(&mut out, "blocked by", &card.blocked_by);
    links(&mut out, "blocks", &card.blocks);
    if !card.pages.is_empty() {
        out.push_str("pages:\n");
        for page in &card.pages {
            let archived = if page.archived { " (archived)" } else { "" };
            writeln!(out, "  {}{archived} — {}", page.slug, page.title).unwrap();
        }
    }
    if !card.frames.is_empty() {
        out.push_str("frames (read_canvas shows one):\n");
        for frame in &card.frames {
            let archived = if frame.archived { " (archived)" } else { "" };
            let (id, canvas) = (&frame.id, &frame.canvas);
            writeln!(out, "  {id} on {canvas}{archived} — {}", frame.title).unwrap();
        }
    }
    mentioned_in(&mut out, card, mentions);
    files(&mut out, &card.attachments);
    if card.comments > 0 {
        writeln!(out, "comments ({}, newest first):", card.comments).unwrap();
        out.push_str(&self::comments(comments));
    }
    out.truncate(out.trim_end().len());
    out
}

pub fn comments(page: &Page<Comment>) -> String {
    let mut out = String::new();
    for comment in &page.items {
        let author = &comment.author;
        let edited = if comment.edited_at.is_some() {
            ", edited"
        } else {
            ""
        };
        let at = time(comment.created_at);
        writeln!(out, "- {} ({}) {at}{edited}:", author.name, author.kind).unwrap();
        quoted(&mut out, &comment.body);
    }
    if let Some(cursor) = &page.next_cursor {
        writeln!(out, "older comments: comments_cursor={cursor}").unwrap();
    }
    out
}

/// One line: `api-auth rev 7, 5120 characters, [api], under backend — How the API authenticates`
pub fn page_line(page: &PageInfo, out: &mut String) {
    write!(
        out,
        "{} rev {}, {} characters",
        page.slug, page.version, page.size
    )
    .unwrap();
    if !page.labels.is_empty() {
        out.push(',');
        labels(out, &page.labels);
    }
    if page.archived_at.is_some() {
        out.push_str(", archived");
    } else if page.position.is_none() {
        out.push_str(", loose");
    } else if let Some(parent) = &page.parent {
        write!(out, ", under {parent}").unwrap();
    }
    if let Some(project) = page.project.told() {
        write!(out, ", in {project}").unwrap();
    }
    let (by, at) = (&page.updated_by.name, time(page.updated_at));
    write!(out, ", {by} {at} — {}", page.title).unwrap();
}

pub fn page(page: &PageInfo) -> String {
    let mut out = String::new();
    page_line(page, &mut out);
    out
}

/// The cards a page is linked to, or mentions, on a line of its head.
pub fn page_cards(out: &mut String, title: &str, cards: &[Link]) {
    if cards.is_empty() {
        return;
    }
    let shown: Vec<String> = cards
        .iter()
        .take(20)
        .map(|card| {
            let archived = if card.archived { " (archived)" } else { "" };
            format!("{}{archived}", card.key)
        })
        .collect();
    write!(out, "\n{title}: {}", shown.join(", ")).unwrap();
    if shown.len() < cards.len() {
        write!(out, " and {} more", cards.len() - shown.len()).unwrap();
    }
}

/// A line for each page of the tree, indented by its level. Where there are several projects, one with its slug comes
/// before the pages of each.
pub fn tree(nodes: &[TreeNode], level: usize, lines: &mut Vec<String>) {
    let mut last = None;
    for node in nodes {
        if let Some(project) = node.project.as_deref().filter(|now| last != Some(*now)) {
            lines.push(format!("# {project}"));
            last = Some(project);
        }
        lines.push(format!(
            "{}{} — {}",
            "  ".repeat(level),
            node.slug,
            node.title
        ));
        tree(&node.children, level + 1, lines);
    }
}

pub fn outline(headings: &[Heading]) -> String {
    let mut out = String::new();
    for heading in headings {
        let indent = "  ".repeat(usize::from(heading.level).saturating_sub(1));
        let (text, size) = (&heading.heading, heading.size);
        writeln!(out, "{indent}{text} (#{}, {size})", heading.anchor).unwrap();
    }
    if headings.is_empty() {
        out.push_str("no headings");
    }
    out
}

pub fn version(slug: &str, version: &VersionInfo) -> String {
    let (n, size, at) = (version.version, version.size, time(version.created_at));
    format!(
        "{slug} rev {n}, {size} characters, {} {at} — {}",
        version.author.name, version.title
    )
}

fn open(count: i64) -> String {
    match count {
        0 => String::new(),
        1 => ", 1 open comment".into(),
        _ => format!(", {count} open comments"),
    }
}

/// One line: `onboarding in site, 4 frames, 2 open comments — Onboarding`
pub fn canvas(canvas: &Canvas, out: &mut String) {
    let project = in_project(&canvas.project);
    let archived = match canvas.archived_at {
        Some(_) => " (archived)",
        None => "",
    };
    let (slug, frames, open) = (&canvas.slug, canvas.frames, open(canvas.open_comments));
    write!(
        out,
        "{slug}{project}{archived}, {frames} frames{open} — {}",
        canvas.name
    )
    .unwrap();
}

/// One line: `0197… html rev 3, 5120 bytes, 1280x800 at 0,0, 1 open comment, bot 2026-12-22 14:03 — Login`
pub fn frame_line(frame: &Frame, out: &mut String) {
    let area = &frame.area;
    write!(
        out,
        "{} {} rev {}, {} bytes, {}x{} at {},{}{}",
        frame.id,
        frame.kind.as_str(),
        frame.version,
        frame.size,
        area.width,
        area.height,
        area.x,
        area.y,
        open(frame.open_comments)
    )
    .unwrap();
    if frame.archived_at.is_some() {
        out.push_str(", archived");
    }
    let (by, at) = (&frame.updated_by.name, time(frame.updated_at));
    write!(out, ", {by} {at} — {}", frame.title).unwrap();
}

/// A frame alone, after a change to it or before what is on it.
pub fn frame(frame: &Frame) -> String {
    let mut out = String::new();
    frame_line(frame, &mut out);
    let project = in_project(&frame.project);
    write!(out, "\non {}{project}", frame.canvas.slug).unwrap();
    out
}

pub fn frame_version(frame: &Frame, version: &FrameVersion) -> String {
    let (n, size, at) = (version.version, version.size, time(version.created_at));
    format!(
        "{} {} rev {n}, {size} bytes, {} {at}, current rev {} — {}",
        frame.id,
        frame.kind.as_str(),
        version.author.name,
        frame.version,
        frame.title
    )
}

/// Each with its number, by which people name it, and its id, which answers and resolves it. Below it is what was answered.
pub fn threads(page: &Page<Thread>) -> String {
    fn said(out: &mut String, comment: &FrameComment, indent: &str) {
        let (author, at) = (&comment.author, time(comment.created_at));
        let edited = if comment.edited_at.is_some() {
            ", edited"
        } else {
            ""
        };
        write!(out, "{} ({}) {at}{edited}", author.name, author.kind).unwrap();
        out.push_str(":\n");
        for line in comment.body.lines() {
            writeln!(out, "{indent}{line}").unwrap();
        }
    }
    let mut out = String::new();
    for thread in &page.items {
        let comment = &thread.comment;
        write!(
            out,
            "- comment {}: {}, rev {}",
            thread.number, comment.id, comment.version
        )
        .unwrap();
        if let (Some(x), Some(y)) = (thread.x, thread.y) {
            write!(out, ", at x={x:.3} y={y:.3}").unwrap();
        }
        if let Some(by) = &thread.resolved_by {
            write!(out, ", resolved by {}", by.name).unwrap();
        }
        out.push_str(", ");
        said(&mut out, comment, "  ");
        for reply in &thread.replies {
            out.push_str("  - ");
            said(&mut out, reply, "    ");
        }
    }
    if let Some(cursor) = &page.next_cursor {
        writeln!(out, "more comments: cursor={cursor}").unwrap();
    }
    out
}

/// One line: `2026-12-22 14:03 codex-api moved card FM-12 Limit login attempts (from: A fazer, …)`
pub fn event(event: &Event, out: &mut String) {
    let payload = &event.payload;
    let text = |key: &str| payload[key].as_str();
    let (at, actor) = (time(event.created_at), &event.actor.name);
    write!(out, "{at} {actor} {} {}", event.verb, event.subject.kind).unwrap();
    let id = text("key").or(text("slug"));
    // A workspace's slug and name are often the same word: say it once.
    let title = text("title")
        .or(text("name"))
        .filter(|title| id.is_none_or(|id| !id.eq_ignore_ascii_case(title)));
    for name in [id, title].into_iter().flatten() {
        write!(out, " {name}").unwrap();
    }
    let details: Vec<String> = payload
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, value)| {
            let told = [
                "key",
                "slug",
                "title",
                "name",
                "lease_seconds",
                "expires_at",
                "from_position",
            ];
            !told.contains(&key.as_str()) && !key.ends_with("_id") && !is_empty(value)
        })
        .map(|(key, value)| {
            let key = if key == "version" { "rev" } else { key };
            format!("{key}: {}", brief(value))
        })
        .collect();
    if !details.is_empty() {
        write!(out, " ({})", clip(&details.join(", "), 300)).unwrap();
    }
    if let Some(project) = event
        .project
        .as_ref()
        .filter(|_| event.subject.kind != "project")
    {
        out.push_str(&in_project(project));
    }
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

/// A value of an event's payload: a card is its key, a page its slug, a change `old → new`.
fn brief(value: &Value) -> String {
    match value {
        Value::Null => "none".into(),
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(brief).collect::<Vec<_>>().join(" "),
        Value::Object(fields) => {
            if let Some(name) = fields.get("key").or(fields.get("slug")) {
                return brief(name);
            }
            if let (Some(from), Some(to)) = (fields.get("from"), fields.get("to")) {
                return format!("{} → {}", brief(from), brief(to));
            }
            let fields = fields.iter().map(|(name, value)| match value {
                Value::Object(inner) if inner.is_empty() => name.clone(),
                value => format!("{name} {}", brief(value)),
            });
            fields.collect::<Vec<_>>().join(", ")
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_reaches_every_character_once() {
        let line = "çãé 123456789\n";
        for text in [
            line.repeat(3000),
            "é".repeat(40_000),
            "short".into(),
            String::new(),
        ] {
            let (mut offset, mut read) = (0, String::new());
            loop {
                let (notice, part) = cut(&text, offset);
                assert!(part.chars().count() <= MAX);
                read += part;
                offset += part.chars().count();
                if !notice.contains("offset=") {
                    break;
                }
                assert!(notice.contains(&format!("offset={offset}\n")), "{notice}");
            }
            assert_eq!(read, text);
        }
        assert_eq!(cut("abc", 10).1, "");
    }
}
