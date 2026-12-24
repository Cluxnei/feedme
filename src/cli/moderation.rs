//! `feedme admin suspend`, `ban`, `reinstate` and what there is to read about them.

use clap::Subcommand;
use clap::builder::BoolishValueParser;

use crate::page::PageRequest;
use crate::service::attachments::records::{self, Facts};
use crate::service::audit::{self, Entry, Via};
use crate::service::overview;
use crate::service::reports::{self, Summary};
use crate::service::suspensions::{self, Kind, NewSuspension, Suspension};
use crate::service::usage::{self, Flag, Window};
use crate::service::{Actor, Role, users};
use crate::{App, Result};

#[derive(Subcommand)]
pub enum Command {
    /// Stop a person, an agent or a workspace from the next request on. Deletes nothing
    ///
    /// Suspending what is suspended already changes its reason and its end. A ban stays: reinstate the
    /// person first.
    Suspend {
        kind: Kind,
        /// A username, `workspace/agent`, or a workspace's slug
        name: String,
        /// What they are told, in their language
        #[arg(long)]
        reason: String,
        /// The day it ends, as it begins in UTC: 2026-12-30 [default: no end]
        #[arg(long, value_name = "DAY")]
        until: Option<String>,
        /// For the instance's admins only
        #[arg(long)]
        note: Option<String>,
        /// The instance admin who does it, for the audit log
        #[arg(long = "as", value_name = "USERNAME")]
        acting: String,
    },
    /// Suspend a person without an end, and keep their username from being used again
    Ban {
        username: String,
        /// What they are told, in their language
        #[arg(long)]
        reason: String,
        /// For the instance's admins only
        #[arg(long)]
        note: Option<String>,
        /// The instance admin who does it, for the audit log
        #[arg(long = "as", value_name = "USERNAME")]
        acting: String,
    },
    /// End a suspension or a ban now
    Reinstate {
        kind: Kind,
        /// A username, `workspace/agent`, or a workspace's slug
        name: String,
        /// Why, for the audit log
        #[arg(long)]
        reason: String,
        /// The instance admin who does it, for the audit log
        #[arg(long = "as", value_name = "USERNAME")]
        acting: String,
    },
    /// Print who a person, an agent or a workspace is, whether they are suspended, and what was done
    /// about them
    ///
    /// Names, roles and dates, and never what they wrote.
    Show {
        kind: Kind,
        /// A username, `workspace/agent`, or a workspace's slug
        name: String,
    },
    /// List who is suspended, and the workspaces that have no active admin
    Suspensions,
    /// Print who uses the instance most, the worst first, with what is out of the ordinary
    ///
    /// Counts only. The server writes them down every minute.
    Usage {
        /// `hour` is this one and the one before it
        #[arg(long, value_enum, default_value = "day")]
        window: Window,
        #[arg(long, value_enum)]
        kind: Option<usage::Kind>,
        /// As JSON, for a script
        #[arg(long)]
        json: bool,
    },
    /// Print how agents use the instance: what needs attention, tools and commands, clients, and work
    ///
    /// Counts only, never what was asked for or written, and for this instance's admins alone: feedme
    /// sends nothing of it to anybody. `serve --overview false` counts nothing.
    Overview {
        /// How long, up to now, compared with as long before: `1d` to `200d`, or `4w`
        #[arg(long, default_value = "7d", value_parser = days)]
        since: i64,
        /// As JSON, for a script
        #[arg(long)]
        json: bool,
        /// The room of a workspace for files, as `serve` has it, to say which are nearly full
        #[arg(
            long,
            env = "FEEDME_MAX_FILES_TOTAL_MB",
            value_name = "MB",
            default_value_t = 1024
        )]
        max_files_total_mb: u64,
        /// Whether the server counts, as `serve` has it: the database does not say
        #[arg(long, env = "FEEDME_OVERVIEW", value_name = "BOOL", default_value_t = true,
              action = clap::ArgAction::Set, value_parser = BoolishValueParser::new())]
        overview: bool,
    },
    /// List what people and agents reported and waits, the oldest first
    Reports {
        /// Those dealt with instead, the newest first
        #[arg(long)]
        closed: bool,
        #[arg(long)]
        cursor: Option<String>,
    },
    /// Print a report with a copy of what was reported. That you did is recorded
    ReadReport {
        /// As `reports` lists it
        reference: String,
        /// The instance admin who reads it, for the audit log
        #[arg(long = "as", value_name = "USERNAME")]
        acting: String,
    },
    /// Mark a report as dealt with
    CloseReport {
        reference: String,
        /// What was done, for the audit log
        #[arg(long)]
        outcome: String,
        /// The instance admin who did it, for the audit log
        #[arg(long = "as", value_name = "USERNAME")]
        acting: String,
    },
    /// Print how many files were refused and why, and what the antivirus found
    Files {
        /// As JSON, for a script
        #[arg(long)]
        json: bool,
    },
    /// Print what is known of an attached file, and how many have the same bytes. Never its name
    ShowFile {
        /// Its id, as a report says it
        id: String,
    },
    /// Remove an attached file, whichever workspace it is in
    ///
    /// Its people see that the instance's administration removed it. Its bytes are deleted some weeks after,
    /// or by `delete-removed-files`.
    RemoveFile {
        id: String,
        /// Why, for the audit log
        #[arg(long)]
        reason: String,
        /// Also every other file with the same bytes, in all workspaces. Asks first, with how many
        #[arg(long)]
        every_copy: bool,
        /// Do not ask
        #[arg(long, requires = "every_copy")]
        yes: bool,
        /// The instance admin who does it, for the audit log
        #[arg(long = "as", value_name = "USERNAME")]
        acting: String,
    },
    /// Print what admins did about abuse, newest first
    AuditLog {
        #[arg(long, default_value = "50", value_parser = clap::value_parser!(u16).range(1..=100))]
        limit: u16,
        /// Go on from an earlier page, with the cursor it ended with
        #[arg(long)]
        cursor: Option<String>,
    },
}

fn days(text: &str) -> std::result::Result<i64, String> {
    let wrong = || "give days or weeks, as 7d or 4w".to_owned();
    let unit = text.chars().last().ok_or_else(wrong)?;
    let times = match unit {
        'd' => 1,
        'w' => 7,
        _ => return Err(wrong()),
    };
    let number: i64 = text[..text.len() - 1].parse().map_err(|_| wrong())?;
    number.checked_mul(times).ok_or_else(wrong)
}

pub fn run(app: &App, command: Command) -> Result<()> {
    let admin = |username: &str| {
        users::by_username(app, &Actor::System, username).map(|user| Actor::user(user.id))
    };
    match command {
        Command::Suspend {
            kind,
            name,
            reason,
            until,
            note,
            acting,
        } => {
            let new = NewSuspension {
                reason,
                note,
                until: until.as_deref().map(suspensions::parse_end).transpose()?,
                ban: false,
                shown: None,
            };
            suspend(app, &admin(&acting)?, kind, &name, new)
        }
        Command::Ban {
            username,
            reason,
            note,
            acting,
        } => {
            let new = NewSuspension {
                reason,
                note,
                until: None,
                ban: true,
                shown: None,
            };
            suspend(app, &admin(&acting)?, Kind::User, &username, new)
        }
        Command::Reinstate {
            kind,
            name,
            reason,
            acting,
        } => {
            let acting = admin(&acting)?;
            let subject =
                suspensions::reinstate(app, &acting, Via::Cli, kind, &name, &reason, None)?;
            println!("reinstated {} {}", kind.as_str(), subject.name);
            Ok(())
        }
        Command::Suspensions => {
            let mut page = PageRequest {
                limit: Some(100),
                cursor: None,
            };
            loop {
                let list = suspensions::list(app, &Actor::System, &page)?;
                for suspension in &list.items {
                    println!("{}", line(suspension));
                }
                page.cursor = list.next_cursor;
                if page.cursor.is_none() {
                    break;
                }
            }
            for slug in suspensions::without_admin(app, &Actor::System)? {
                println!("workspace {slug} has no active admin: name one with set-member");
            }
            Ok(())
        }
        Command::Usage { window, kind, json } => {
            let rows = usage::report(app, &Actor::System, window, kind)?;
            if json {
                let rows = serde_json::to_string_pretty(&rows).map_err(crate::Error::internal)?;
                println!("{rows}");
                return Ok(());
            }
            println!("requests  changes  refused  limited  storage-kb  growth-kb  who");
            for row in &rows {
                let kb = |bytes: Option<i64>| {
                    bytes.map_or("-".into(), |bytes| (bytes / 1024).to_string())
                };
                let mut unusual: Vec<&str> =
                    row.flags.iter().map(|flag| flag_words(*flag)).collect();
                if row.suspended {
                    unusual.push("suspended");
                }
                println!(
                    "{:>8} {:>8} {:>8} {:>8} {:>11} {:>10}  {} {}{}",
                    row.requests,
                    row.writes,
                    row.refused,
                    row.limited,
                    kb(row.storage),
                    kb(row.growth),
                    row.kind.as_str(),
                    row.name,
                    if unusual.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", unusual.join(", "))
                    },
                );
            }
            Ok(())
        }
        Command::Overview {
            since,
            json,
            max_files_total_mb,
            overview: counting,
        } => {
            let room = max_files_total_mb.saturating_mul(1024 * 1024);
            let mut report = overview::report(app, &Actor::System, since, room)?;
            // This process counts nothing: what matters is whether the server does.
            report.counting = counting;
            if json {
                let report =
                    serde_json::to_string_pretty(&report).map_err(crate::Error::internal)?;
                println!("{report}");
            } else {
                print!("{}", super::overview::text(&report));
            }
            Ok(())
        }
        Command::Reports { closed, cursor } => {
            let page = PageRequest {
                limit: Some(100),
                cursor,
            };
            let list = reports::list(app, &Actor::System, closed, &page)?;
            for report in &list.items {
                println!("{}", report_line(report));
            }
            if let Some(cursor) = list.next_cursor {
                eprintln!("more with --cursor {cursor}");
            }
            Ok(())
        }
        Command::ReadReport { reference, acting } => {
            let report = reports::read(app, &admin(&acting)?, Via::Cli, &reference)?;
            println!("{}", report_line(&report.summary));
            // Others wrote it: no control character of theirs reaches the terminal.
            println!("\n{}\n", plain(&report.title));
            match &report.file {
                Some(file) => println!(
                    "{} {} {} bytes sha256:{}\nto remove it: feedme admin remove-file",
                    report.subject_id, file.kind, file.size, file.sha256
                ),
                None => println!("{}", plain(&report.body)),
            }
            Ok(())
        }
        Command::CloseReport {
            reference,
            outcome,
            acting,
        } => {
            let report = reports::close(app, &admin(&acting)?, Via::Cli, &reference, &outcome)?;
            println!("closed report {}", report.reference);
            Ok(())
        }
        Command::Files { json } => files(app, json),
        Command::ShowFile { id } => {
            println!("{}", file_line(&records::facts(app, &Actor::System, &id)?));
            Ok(())
        }
        Command::RemoveFile {
            id,
            reason,
            every_copy,
            yes,
            acting,
        } => {
            let admin = admin(&acting)?;
            if !every_copy {
                let removed = records::remove(app, &admin, Via::Cli, &id, &reason)?;
                println!("removed {}", file_line(&removed));
                return Ok(());
            }
            let facts = records::facts(app, &admin, &id)?;
            println!("{}", file_line(&facts));
            if !yes {
                eprint!(
                    "remove {} files from {} workspaces? Type {} to go on: ",
                    facts.copies, facts.workspaces, facts.copies
                );
                let mut answer = String::new();
                std::io::stdin()
                    .read_line(&mut answer)
                    .map_err(crate::Error::internal)?;
                if answer.trim() != facts.copies.to_string() {
                    return Err(crate::Error::Conflict("nothing was removed".into()));
                }
            }
            let removed = records::remove_copies(app, &admin, Via::Cli, &id, &reason)?;
            println!("removed {removed} files");
            Ok(())
        }
        Command::Show { kind, name } => show(app, kind, &name),
        Command::AuditLog { limit, cursor } => {
            let page = PageRequest {
                limit: Some(limit.into()),
                cursor,
            };
            let list = audit::list(app, &Actor::System, None, &page)?;
            for entry in &list.items {
                println!("{}", entry_line(entry));
            }
            if let Some(cursor) = list.next_cursor {
                eprintln!("more with --cursor {cursor}");
            }
            Ok(())
        }
    }
}

fn file_line(facts: &Facts) -> String {
    format!(
        "{} {} {} bytes sha256:{}\nin {}, attached by {} {}; {} files with these bytes, in {} workspaces",
        facts.id,
        facts.kind,
        facts.size,
        facts.sha256,
        facts.workspace,
        facts.author,
        facts.created_at.rfc3339(),
        facts.copies,
        facts.workspaces,
    )
}

/// Whether the antivirus answers is in the log of the server and at /admin/files: this is another process.
fn files(app: &App, json: bool) -> Result<()> {
    let refused = records::refusals(app, &Actor::System)?;
    let page = PageRequest {
        limit: Some(100),
        cursor: None,
    };
    let infected = records::infected(app, &Actor::System, &page)?.items;
    if json {
        let all = serde_json::json!({ "refused": refused, "infected": infected });
        let all = serde_json::to_string_pretty(&all).map_err(crate::Error::internal)?;
        println!("{all}");
        return Ok(());
    }
    println!("   today     week  90 days  refused for");
    for row in &refused {
        println!(
            "{:>8} {:>8} {:>8}  {}",
            row.day, row.week, row.all, row.reason
        );
    }
    for found in &infected {
        println!(
            "{} {} {} {}: {} {} bytes sha256:{}{}",
            found.created_at.rfc3339(),
            plain(&found.signature),
            found.author_kind,
            found.author,
            found.kind,
            found.size,
            found.sha256,
            found
                .attachment_id
                .as_ref()
                .map_or(String::new(), |id| format!(", still there as {id}")),
        );
    }
    Ok(())
}

fn suspend(app: &App, actor: &Actor, kind: Kind, name: &str, new: NewSuspension) -> Result<()> {
    let outcome = suspensions::suspend(app, actor, Via::Cli, kind, name, new)?;
    println!("{}", line(&outcome.suspension));
    if outcome.claims_released > 0 {
        println!("claims released: {}", outcome.claims_released);
    }
    for slug in outcome.without_admin {
        println!(
            "workspace {slug} is left without an active admin. It goes on for its members: name \
             another with set-member, or suspend it too"
        );
    }
    Ok(())
}

fn entry_line(entry: &Entry) -> String {
    let until = entry.details["until"].as_str();
    let report = entry.details["report"].as_str();
    format!(
        "{} {} ({}) {} {} {}{}{}: {}",
        entry.created_at.rfc3339(),
        entry.actor,
        entry.via,
        entry.action,
        entry.subject.kind.as_str(),
        entry.subject.name,
        until.map_or(String::new(), |until| format!(" until {until}")),
        report.map_or(String::new(), |report| format!(" (report {report})")),
        plain(&entry.reason),
    )
}

fn show(app: &App, kind: Kind, name: &str) -> Result<()> {
    let about = suspensions::about(app, &Actor::System, kind, name)?;
    let subject = &about.subject;
    let gone = about.deactivated_at.map(|at| at.rfc3339());
    println!(
        "{} {} ({}){}, since {}{}",
        kind.as_str(),
        subject.name,
        plain(&about.name),
        if about.is_admin {
            ", instance admin"
        } else {
            ""
        },
        about.created_at.rfc3339(),
        gone.map_or(String::new(), |at| format!(", deactivated {at}")),
    );
    if let Some(suspension) = &about.suspension {
        println!("{}", line(suspension));
        if let Some(note) = &suspension.note {
            println!("note for admins: {}", plain(note));
        }
    }
    for other in &about.stopped_by {
        println!("stopped as long as this lasts: {}", line(other));
    }
    let people = match kind {
        Kind::Agent => "answers to",
        _ => "people",
    };
    for (title, list) in [
        (people, &about.people),
        ("workspaces", &about.workspaces),
        ("agents", &about.agents),
    ] {
        if !list.is_empty() {
            println!("{title}:");
        }
        for other in list {
            let role = other
                .role
                .map_or("no longer in the workspace", Role::as_str);
            println!("  {} ({role})", other.subject.name);
        }
    }
    let of = Some((kind, subject.id.as_str()));
    let history = audit::list(app, &Actor::System, of, &PageRequest::default())?;
    if !history.items.is_empty() {
        println!("history, newest first:");
    }
    for entry in &history.items {
        println!("  {}", entry_line(entry));
    }
    if history.next_cursor.is_some() {
        println!("  and older: audit-log has it all");
    }
    Ok(())
}

fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

fn report_line(report: &Summary) -> String {
    let author = report
        .author
        .as_ref()
        .map(|author| format!(", written by {} {}", author.kind.as_str(), author.name));
    let outcome = report
        .outcome
        .as_ref()
        .map(|outcome| format!(" [{outcome}]"));
    format!(
        "{} {} {} in {}, reported by {} {}{}: {}{}",
        report.reference,
        report.created_at.rfc3339(),
        report.what,
        report.workspace,
        report.reporter.kind.as_str(),
        report.reporter.name,
        author.unwrap_or_default(),
        plain(&report.reason),
        outcome.unwrap_or_default(),
    )
}

fn flag_words(flag: Flag) -> &'static str {
    match flag {
        Flag::Limited => "reached a limit",
        Flag::Refused => "many refused logins",
        Flag::Requests => "far more requests than usual",
        Flag::Writes => "far more changes than usual",
        Flag::Growth => "growing fast",
    }
}

fn line(suspension: &Suspension) -> String {
    let subject = &suspension.subject;
    let until = match suspension.until {
        Some(until) => format!("until {}", until.rfc3339()),
        None => "without an end".into(),
    };
    format!(
        "{} {} {} {until} (reference {}): {}",
        subject.kind.as_str(),
        subject.name,
        if suspension.ban {
            "banned"
        } else {
            "suspended"
        },
        suspension.reference(),
        suspension.reason,
    )
}
