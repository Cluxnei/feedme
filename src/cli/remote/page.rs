//! The wiki. An edit that adds or that names what it replaces is made on the current version, and
//! made again if another gets in between: it cannot lose anything. One that replaces a text whole
//! needs `--base-version`, the version that whoever wrote it had read.

use serde_json::{Value, json};
use ureq::http::Method;

use super::failure::{Failure, Result};
use super::http::{Client, Paging};
use super::input::{Body, either, labels};
use super::output::{Output, text, when, words};
use super::project::{Of, put};
use super::{attachment, show_list};

/// How often to redo an edit that others keep getting ahead of.
pub const ATTEMPTS: usize = 8;

#[derive(clap::Args)]
pub struct Saving {
    /// The version you read. The edit is refused if the page has changed since
    #[arg(long, value_name = "N")]
    base_version: Option<i64>,
    /// What the edit does, for the page's history
    #[arg(long)]
    summary: Option<String>,
}

#[derive(clap::Subcommand)]
pub enum Command {
    /// Print the wiki's tree: slugs and titles
    Tree {
        #[command(flatten)]
        of: Of,
    },
    /// List pages, the latest change first
    List {
        /// Only the pages outside the tree
        #[arg(long)]
        loose: bool,
        /// Only pages with this label
        #[arg(long)]
        label: Option<String>,
        /// The archived pages instead
        #[arg(long)]
        archived: bool,
        #[command(flatten)]
        of: Of,
        #[command(flatten)]
        paging: Paging,
    },
    /// Read a page: what it is, then its text
    Show {
        page: String,
        /// Only the headings, each with the size of what is under it
        #[arg(long, conflicts_with_all = ["section", "at"])]
        outline: bool,
        /// Only what is under this heading, by its text or its anchor in the outline
        #[arg(long, value_name = "HEADING")]
        section: Option<String>,
        /// As it was in this version
        #[arg(long, value_name = "N", conflicts_with = "section")]
        at: Option<i64>,
        /// Print the text alone, for a file, and the version on stderr
        #[arg(long, conflicts_with = "outline")]
        body: bool,
    },
    /// Create a page
    Create {
        /// Shown above the text: do not repeat it there
        title: String,
        #[command(flatten)]
        body: Body,
        /// Its name in links and commands [default: made from the title]
        #[arg(long)]
        slug: Option<String>,
        /// Separated by commas
        #[arg(long, value_delimiter = ',')]
        labels: Vec<String>,
        #[command(flatten)]
        of: Of,
        /// Put it under this page, in its project [default: at the top of the tree]
        #[arg(long, value_name = "PAGE")]
        parent: Option<String>,
        /// Keep it out of the tree: a report or a note
        #[arg(long, conflicts_with_all = ["parent", "position"])]
        loose: bool,
        /// Its place among its siblings, from 0 [default: the last]
        #[arg(long, value_name = "N")]
        position: Option<u32>,
        /// Link it to this card, such as the one it reports on
        #[arg(long)]
        card: Option<String>,
    },
    /// Replace a page's whole text, its title, or both
    ///
    /// A new text needs --base-version, the version you read, which `page show` prints. To change
    /// a part of a page use `append`, `replace` or `section`.
    Edit {
        page: String,
        #[arg(long)]
        title: Option<String>,
        #[command(flatten)]
        body: Body,
        #[command(flatten)]
        saving: Saving,
    },
    /// Add a block at the end. Needs no version: nothing can be lost
    Append {
        page: String,
        #[command(flatten)]
        body: Body,
        #[command(flatten)]
        saving: Saving,
    },
    /// Replace a passage that is in the page exactly once. Needs no version
    Replace {
        page: String,
        /// The passage as it is now
        #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
        old: Option<String>,
        /// Read it from a file, or `-` for stdin
        #[arg(long, value_name = "FILE", conflicts_with = "old")]
        old_file: Option<String>,
        /// What to put there. '' deletes the passage
        #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
        new: Option<String>,
        /// Read it from a file, or `-` for stdin
        #[arg(long, value_name = "FILE", conflicts_with = "new")]
        new_file: Option<String>,
        #[command(flatten)]
        saving: Saving,
    },
    /// Replace what is under a heading, subsections included. Needs --base-version
    Section {
        page: String,
        /// The heading's text, or its anchor in the outline. It stays
        heading: String,
        #[command(flatten)]
        body: Body,
        #[command(flatten)]
        saving: Saving,
    },
    /// Attach files to a page: images, reports
    Attach {
        page: String,
        #[command(flatten)]
        files: attachment::Files,
    },
    /// Change a page's slug. Links with the old one keep working
    Rename { page: String, slug: String },
    /// Set a page's labels, replacing the ones it has. None clears them
    Label { page: String, labels: Vec<String> },
    /// Move a page, with what is under it
    #[command(group(clap::ArgGroup::new("to").args(["parent", "top_level", "loose", "project"])))]
    Move {
        page: String,
        /// Under this page
        #[arg(long, value_name = "PAGE")]
        parent: Option<String>,
        /// To the top of the tree, under no page
        #[arg(long)]
        top_level: bool,
        /// To the top of the tree of another project, by slug or id
        #[arg(long)]
        project: Option<String>,
        /// Out of the tree
        #[arg(long, conflicts_with = "position")]
        loose: bool,
        /// Its place among its siblings, from 0. Alone, it keeps the parent
        #[arg(long, value_name = "N")]
        position: Option<u32>,
    },
    /// Archive a page, with every page under it
    Archive { page: String },
    /// Bring back a page, with what was archived along with it
    Unarchive { page: String },
    /// List a page's versions, newest first
    Versions {
        page: String,
        #[command(flatten)]
        paging: Paging,
    },
    /// Show what changed between two versions
    ///
    /// By default, what the current version changed. With --from alone, all that changed since.
    Diff {
        page: String,
        #[arg(long, value_name = "N")]
        from: Option<i64>,
        #[arg(long, value_name = "N")]
        to: Option<i64>,
    },
    /// Save an old version's title and text again, as a new version. Needs --base-version
    Restore {
        page: String,
        /// The version to bring back
        version: i64,
        #[command(flatten)]
        saving: Saving,
    },
    /// List the pages that link to this one
    Backlinks {
        page: String,
        #[command(flatten)]
        paging: Paging,
    },
}

pub fn run(command: Command, client: &Client, output: Output) -> Result<()> {
    let saved = match command {
        Command::Attach { page, files } => {
            return attachment::attach(client, output, ["pages", &page], files);
        }
        Command::Tree { of } => {
            let query: Vec<_> = of
                .wanted()
                .map(|one| ("project", one))
                .into_iter()
                .collect();
            let tree = client.ask(Method::GET, &["tree"], &query, None)?;
            output.show(&tree, |tree| {
                let mut text = String::new();
                branch(&tree["items"], 0, &mut text);
                if text.is_empty() {
                    text.push_str("no pages");
                }
                text
            });
            return Ok(());
        }
        Command::List {
            loose,
            label,
            archived,
            of,
            paging,
        } => {
            let mut query = Vec::new();
            query.extend(loose.then(|| ("place", "loose".into())));
            query.extend(label.map(|label| ("label", label)));
            query.extend(archived.then(|| ("archived", "true".into())));
            query.extend(of.wanted().map(|project| ("project", project)));
            let list = client.list(&["pages"], &query, &paging)?;
            show_list(output, &list, "no pages", line);
            return Ok(());
        }
        Command::Show {
            page,
            outline,
            section,
            at,
            body,
        } => return show(client, output, &page, outline, section, at, body),
        Command::Create {
            title,
            body,
            slug,
            labels: with,
            of,
            parent,
            loose,
            position,
            card,
        } => {
            // A page goes where its parent is.
            let project = match &parent {
                Some(_) => of.given(),
                None => of.wanted(),
            };
            let mut new = json!({
                "title": title,
                "body": body.read()?.unwrap_or_default(),
                "slug": slug,
                "labels": labels(with),
                "place": if loose { "loose" } else { "wiki" },
                "parent": parent,
                "position": position,
                "card": card,
            });
            put(&mut new, project);
            let page = client.send(Method::POST, &["pages"], new)?;
            if let Some(card) = &card {
                output.note(&format!("linked to {card}"));
            }
            page
        }
        Command::Edit {
            page,
            title,
            body,
            saving,
        } => {
            let body = body.read()?;
            let mut edit = json!({});
            match (&title, &body) {
                (None, None) => {
                    return Err(Failure::usage(
                        "nothing to change: give --title, --body or --body-file",
                    ));
                }
                (_, Some(_)) => saving.required("--body replaces the whole text", &page)?,
                _ => {}
            }
            if let Some(title) = title {
                edit["title"] = title.into();
            }
            if let Some(body) = body {
                edit["body"] = body.into();
            }
            save(client, &page, edit, saving)?
        }
        Command::Append { page, body, saving } => {
            let edit = json!({ "append": body.required()? });
            save(client, &page, edit, saving)?
        }
        Command::Replace {
            page,
            old,
            old_file,
            new,
            new_file,
            saving,
        } => {
            if old_file.as_deref() == Some("-") && new_file.as_deref() == Some("-") {
                return Err(Failure::usage("only one of the two can come from stdin"));
            }
            let from_files = old_file.is_some() && new_file.is_some();
            let missing = |what| Failure::usage(format!("give --{what} or --{what}-file"));
            let mut old = either(old, old_file)?.ok_or_else(|| missing("old"))?;
            let mut new = either(new, new_file)?.ok_or_else(|| missing("new"))?;
            // The line break that ends a file is not part of a passage in the middle of a line.
            if from_files && old.ends_with('\n') && new.ends_with('\n') {
                old.pop();
                new.pop();
            }
            let edit = json!({ "replace": { "old": old, "new": new } });
            save(client, &page, edit, saving)?
        }
        Command::Section {
            page,
            heading,
            body,
            saving,
        } => {
            saving.required("this replaces all that is under the heading", &page)?;
            let section = json!({ "heading": heading, "body": body.required()? });
            save(client, &page, json!({ "section": section }), saving)?
        }
        Command::Rename { page, slug } => {
            let path = ["pages", page.as_str(), "slug"];
            client.send(Method::PUT, &path, json!({ "slug": slug }))?
        }
        Command::Label { page, labels: with } => {
            let path = ["pages", page.as_str(), "labels"];
            client.send(Method::PUT, &path, json!({ "labels": labels(with) }))?
        }
        Command::Move {
            page,
            parent,
            top_level,
            project,
            loose,
            position,
        } => {
            let to = if loose {
                json!({ "place": "loose" })
            } else if project.is_some() {
                json!({ "place": "wiki", "project": project, "position": position })
            } else if parent.is_some() || top_level {
                json!({ "place": "wiki", "parent": parent, "position": position })
            } else if position.is_some() {
                let parent = info(client, &page)?["parent"].take();
                json!({ "place": "wiki", "parent": parent, "position": position })
            } else {
                return Err(Failure::usage(
                    "where to? Give --parent, --top-level, --project, --loose or --position",
                ));
            };
            client.send(Method::POST, &["pages", &page, "move"], to)?
        }
        Command::Archive { page } => {
            client.ask(Method::POST, &["pages", &page, "archive"], &[], None)?
        }
        Command::Unarchive { page } => {
            client.ask(Method::POST, &["pages", &page, "unarchive"], &[], None)?
        }
        Command::Versions { page, paging } => {
            let list = client.list(&["pages", &page, "versions"], &[], &paging)?;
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
                    "{} {} {}, {} characters{restored}{summary}",
                    version["version"],
                    when(version, "/created_at"),
                    text(version, "/author/name"),
                    version["size"],
                )
            });
            return Ok(());
        }
        Command::Diff { page, from, to } => {
            let mut query = Vec::new();
            query.extend(from.map(|from| ("from", from.to_string())));
            query.extend(to.map(|to| ("to", to.to_string())));
            let diff = client.ask(Method::GET, &["pages", &page, "diff"], &query, None)?;
            output.show(&diff, |diff| {
                let mut text_ =
                    format!("{page}, from version {} to {}\n", diff["from"], diff["to"]);
                let (old, new) = (text(diff, "/from_title"), text(diff, "/to_title"));
                if !old.is_empty() && old != new {
                    text_ += &format!("title: \"{old}\" -> \"{new}\"\n");
                }
                text_ + text(diff, "/diff")
            });
            return Ok(());
        }
        Command::Restore {
            page,
            version,
            saving,
        } => {
            saving.required("this replaces the whole text", &page)?;
            let how = json!({ "base_version": saving.base_version, "summary": saving.summary });
            let path = ["pages", &page, "versions", &version.to_string(), "restore"];
            let restored = client.send(Method::POST, &path, how);
            restored.map_err(|failure| explain(failure, &page, saving.base_version))?
        }
        Command::Backlinks { page, paging } => {
            let list = client.list(&["pages", &page, "backlinks"], &[], &paging)?;
            show_list(output, &list, "no page links here", |page| {
                format!("{}: {}", text(page, "/slug"), text(page, "/title"))
            });
            return Ok(());
        }
    };
    output.show(&saved, line);
    Ok(())
}

impl Saving {
    fn required(&self, why: &str, page: &str) -> Result<()> {
        if self.base_version.is_some() {
            return Ok(());
        }
        Err(Failure::usage(format!(
            "{why}: say which version you read with --base-version N, so that nobody else's \
             change is lost. `feedme page show {page}` prints it"
        )))
    }
}

/// Everything about a page but its text.
fn info(client: &Client, page: &str) -> Result<Value> {
    let outline = [("view", "outline".into())];
    client.ask(Method::GET, &["pages", page], &outline, None)
}

/// Saves on the version given or, for an edit that may do without, on whichever is the current one.
fn save(client: &Client, page: &str, mut edit: Value, saving: Saving) -> Result<Value> {
    if let Some(summary) = saving.summary {
        edit["summary"] = summary.into();
    }
    let mut attempt = 1;
    loop {
        edit["base_version"] = match saving.base_version {
            Some(base) => base.into(),
            None => info(client, page)?["version"].take(),
        };
        match client.send(Method::PATCH, &["pages", page], edit.clone()) {
            Err(failure)
                if failure.is_stale() && saving.base_version.is_none() && attempt < ATTEMPTS =>
            {
                attempt += 1;
            }
            Err(failure) => return Err(explain(failure, page, saving.base_version)),
            Ok(saved) => return Ok(saved),
        }
    }
}

fn explain(failure: Failure, page: &str, base: Option<i64>) -> Failure {
    match base {
        Some(base) if failure.is_stale() => failure.hint(&format!(
            "`feedme page diff {page} --from {base}` shows what you missed: take it in, and edit \
             again on the new version"
        )),
        _ => failure,
    }
}

fn show(
    client: &Client,
    output: Output,
    page: &str,
    outline: bool,
    section: Option<String>,
    at: Option<i64>,
    body: bool,
) -> Result<()> {
    let found = match at {
        Some(version) => client.fetch(&["pages", page, "versions", &version.to_string()])?,
        None => {
            let mut query = Vec::new();
            query.extend(outline.then(|| ("view", "outline".into())));
            query.extend(section.as_ref().map(|heading| ("section", heading.clone())));
            client.ask(Method::GET, &["pages", page], &query, None)?
        }
    };
    let content = if section.is_some() {
        text(&found, "/section/body")
    } else {
        text(&found, "/body")
    };
    if body && !output.json {
        // As it is, with no line break of ours, so that saving it again changes nothing.
        output.write(content);
        if at.is_none() {
            output.note(&format!("version {}", found["version"]));
        }
        return Ok(());
    }
    output.show(&found, |found| {
        let mut head = match at {
            Some(_) => format!(
                "{page}: {}\nversion: {}, by {} at {}\n",
                text(found, "/title"),
                found["version"],
                text(found, "/author/name"),
                when(found, "/created_at")
            ),
            None => describe(found),
        };
        for heading in found["outline"].as_array().into_iter().flatten() {
            let level = heading["level"].as_u64().unwrap_or(1) as usize;
            head += &format!(
                "\n{} {} (#{}, {} characters)",
                "#".repeat(level),
                text(heading, "/heading"),
                text(heading, "/anchor"),
                heading["size"]
            );
        }
        if section.is_some() {
            head += &format!("section: {}\n", text(found, "/section/heading"));
        }
        format!("{head}\n{content}")
    });
    Ok(())
}

fn describe(page: &Value) -> String {
    let mut head = format!("{}: {}\n", text(page, "/slug"), text(page, "/title"));
    head += &format!(
        "version: {}, by {} at {}\n",
        page["version"],
        text(page, "/updated_by/name"),
        when(page, "/updated_at")
    );
    let labels = words(&page["labels"]).join(", ");
    let place = match (text(page, "/place"), text(page, "/parent")) {
        ("loose", _) => "loose".into(),
        (_, "") => String::new(),
        (_, parent) => format!("under {parent}"),
    };
    let archived = when(page, "/archived_at");
    let cards = page["cards"].as_array().into_iter().flatten();
    let cards = cards.map(|card| {
        let mut said = text(card, "/key").to_owned();
        if card["done"] == true {
            said += " (done)";
        }
        if card["archived"] == true {
            said += " (archived)";
        }
        said
    });
    let cards = cards.collect::<Vec<_>>().join(", ");
    for (name, value) in [
        ("labels", labels),
        ("place", place),
        ("cards", cards),
        ("archived", archived),
    ] {
        if !value.is_empty() {
            head += &format!("{name}: {value}\n");
        }
    }
    head + &attachment::lines(page, &format!("--page {}", text(page, "/slug")))
}

fn line(page: &Value) -> String {
    let labels = words(&page["labels"]).join(", ");
    let labels = if labels.is_empty() {
        labels
    } else {
        format!(" [{labels}]")
    };
    let archived = if page["archived_at"].is_null() {
        ""
    } else {
        " (archived)"
    };
    format!(
        "{}: {}{labels}{archived}, version {}, {} characters",
        text(page, "/slug"),
        text(page, "/title"),
        page["version"],
        page["size"]
    )
}

fn branch(nodes: &Value, depth: usize, into: &mut String) {
    let mut last = None;
    for node in nodes.as_array().into_iter().flatten() {
        // Said where there are several.
        let project = node["project"].as_str();
        if let Some(project) = project.filter(|_| project != last) {
            *into += &format!("# {project}\n");
            last = Some(project);
        }
        let indent = "  ".repeat(depth);
        *into += &format!(
            "{indent}{}: {}\n",
            text(node, "/slug"),
            text(node, "/title")
        );
        branch(&node["children"], depth + 1, into);
    }
}
