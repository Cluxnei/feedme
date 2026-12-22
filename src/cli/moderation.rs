//! `feedme admin suspend`, `ban`, `reinstate` and what there is to read about them.

use clap::Subcommand;

use crate::page::PageRequest;
use crate::service::audit::{self, Via};
use crate::service::suspensions::{self, Kind, NewSuspension, Suspension};
use crate::service::{Actor, users};
use crate::{App, Result};

#[derive(Subcommand)]
pub enum Command {
    /// Stop a person, an agent or a workspace from the next request on. Deletes nothing
    ///
    /// Suspending what is suspended already changes its reason and its end.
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
    /// List who is suspended, and the workspaces that have no active admin
    Suspensions,
    /// Print what admins did about abuse, newest first
    AuditLog {
        #[arg(long, default_value = "50", value_parser = clap::value_parser!(u16).range(1..=100))]
        limit: u16,
        /// Go on from an earlier page, with the cursor it ended with
        #[arg(long)]
        cursor: Option<String>,
    },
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
            let subject = suspensions::reinstate(app, &acting, Via::Cli, kind, &name, &reason)?;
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
        Command::AuditLog { limit, cursor } => {
            let page = PageRequest {
                limit: Some(limit.into()),
                cursor,
            };
            let list = audit::list(app, &Actor::System, None, &page)?;
            for entry in &list.items {
                let until = entry.details["until"].as_str();
                println!(
                    "{} {} ({}) {} {} {}{}: {}",
                    entry.created_at.rfc3339(),
                    entry.actor,
                    entry.via,
                    entry.action,
                    entry.subject.kind.as_str(),
                    entry.subject.name,
                    until.map_or(String::new(), |until| format!(" until {until}")),
                    entry.reason,
                );
            }
            if let Some(cursor) = list.next_cursor {
                eprintln!("more with --cursor {cursor}");
            }
            Ok(())
        }
    }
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
