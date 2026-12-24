//! Connecting an agent: from nothing to its first call, for a person. It is made of what `agents`,
//! `tokens` and `codes` do, in one transaction.

use super::access::{Access, Actor, Role};
use super::agents::{self, Agent};
use super::codes::{self, Code};
use super::members::{self, Member};
use super::suspensions::{self, Refusal};
use super::tokens::{self, CreatedToken, Ended, Token};
use super::workspaces::{self, Workspace};
use crate::db::PlatformTx;
use crate::page::PageRequest;
use crate::{App, Error, Result};

/// The label of the tokens that are made here to be shown.
pub const LABEL: &str = "mcp";

/// How many times one person may ask for a token in the throttle's window.
const ATTEMPTS: usize = 20;

pub enum Start {
    /// A new agent. Or one of the actor's own by this name that never connected: a form sent twice.
    New { name: String },
    /// A new token for an agent there is, in place of `replaces`.
    Again {
        agent: String,
        replaces: Option<String>,
    },
}

/// All there is to connect with, each shown this once.
pub struct Setup {
    pub agent: Agent,
    /// For what a person sets up themselves.
    pub token: CreatedToken,
    /// For what they paste into a conversation.
    pub code: Code,
}

pub fn begin(app: &App, actor: &Actor, slug: &str, start: &Start) -> Result<Setup> {
    app.platform_write(|tx| {
        let access = Access::require(tx, actor, slug, Role::Admin)?;
        app.token_throttle()
            .count(actor.id().unwrap_or_default(), ATTEMPTS)?;
        let agent = match start {
            Start::New { name } => match agents::find(tx, &access, name) {
                Ok(agent) if is_pending(&agent, actor) => {
                    suspensions::refuse_connecting(tx, &access, &agent)?;
                    agent
                }
                // Its name stays its own, and no token of it works again.
                Ok(agent) if agent.deactivated_at.is_some() => {
                    return Err(Refusal::Deactivated.into());
                }
                Ok(_) | Err(Error::NotFound(_)) => agents::insert(tx, &access, name, Role::Member)?,
                Err(error) => return Err(error),
            },
            Start::Again { agent, replaces } => {
                let agent = agents::find(tx, &access, agent)?;
                if agent.deactivated_at.is_some() {
                    return Err(Refusal::Deactivated.into());
                }
                suspensions::refuse_connecting(tx, &access, &agent)?;
                if let Some(old) = replaces {
                    let old = tokens::find(tx, &agent, old)?;
                    let ended = match old.last_used_at {
                        None => Ended::ByNew,
                        Some(_) => Ended::Revoked,
                    };
                    tokens::end(tx, &access, &agent, &old, ended)?;
                }
                agent
            }
        };
        end_unused(tx, &access, &agent, Ended::ByNew)?;
        let token = tokens::insert(tx, &access, &agent, LABEL)?;
        let code = codes::insert(tx, &access, &agent)?;
        // Again: whoever gave it a token may answer for it now.
        let agent = agents::find(tx, &access, &agent.id)?;
        Ok(Setup { agent, token, code })
    })
}

/// Ends the tokens that were shown and never used, and the codes given out with them.
pub(super) fn end_unused(
    tx: &PlatformTx,
    access: &Access,
    agent: &Agent,
    ended: Ended,
) -> Result<()> {
    for token in tokens::working(tx, access, Some(agent))? {
        if token.label == LABEL && token.last_used_at.is_none() {
            tokens::end(tx, access, agent, &token, ended)?;
        }
    }
    tx.execute("DELETE FROM agent_codes WHERE agent_id = ?1", [&agent.id])?;
    Ok(())
}

/// Created by the actor, and still to connect.
fn is_pending(agent: &Agent, actor: &Actor) -> bool {
    agent.deactivated_at.is_none()
        && agent.last_seen_at.is_none()
        && actor.id() == Some(&agent.created_by)
}

/// Where someone is with connecting an agent.
pub enum Progress {
    /// They cannot create agents here. These people can.
    Ask(Vec<Member>),
    /// Nothing is under way. The name is free.
    Start { suggested: String },
    /// This agent was given a token, which cannot be shown again.
    Waiting { agent: Agent, token: Token },
    /// It came, with a token at least as new as the last one shown.
    Connected { agent: Agent },
    /// It is suspended: nothing that it could be given works.
    Suspended { agent: Agent },
}

/// `agent` is the one to look at. By default, the newest one of the actor's that never connected and can.
pub fn progress(app: &App, actor: &Actor, slug: &str, agent: Option<&str>) -> Result<Progress> {
    let access = workspaces::get(app, actor, slug)?;
    if access.role < Role::Admin {
        return Ok(Progress::Ask(admins(app, actor, slug)?));
    }
    let suggested = |taken: &[Agent]| Progress::Start {
        suggested: suggest(app, actor, taken),
    };
    let is_suspended = |agent: &Agent| {
        app.platform_read(|connection| {
            let access = Access::require(connection, actor, slug, Role::Admin)?;
            match suspensions::refuse_connecting(connection, &access, agent) {
                Err(Error::Suspending(Refusal::AgentSuspended)) => Ok(true),
                other => other.map(|()| false),
            }
        })
    };
    let agent = match agent {
        Some(agent) => {
            let agent = agents::get(app, actor, slug, agent)?;
            if agent.deactivated_at.is_none() && is_suspended(&agent)? {
                return Ok(Progress::Suspended { agent });
            }
            agent
        }
        None => {
            let all = all_agents(app, actor, slug)?;
            let mut pending: Vec<&Agent> = Vec::new();
            for agent in all.iter().filter(|agent| is_pending(agent, actor)) {
                if !is_suspended(agent)? {
                    pending.push(agent);
                }
            }
            match pending.into_iter().max_by_key(|agent| &agent.id) {
                Some(agent) => agent.clone(),
                None => return Ok(suggested(&all)),
            }
        }
    };
    let newest = app.platform_read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Admin)?;
        Ok(tokens::working(connection, &access, Some(&agent))?
            .into_iter()
            .next())
    })?;
    Ok(match newest {
        Some(token) if token.last_used_at.is_none() => Progress::Waiting { agent, token },
        Some(_) => Progress::Connected { agent },
        None => suggested(&all_agents(app, actor, slug)?),
    })
}

/// Whether the agent has called with this token, or with one that was made after it.
pub fn has_connected(
    app: &App,
    actor: &Actor,
    slug: &str,
    agent: &str,
    token: &str,
) -> Result<(Agent, bool)> {
    app.platform_read(|connection| {
        let access = Access::require(connection, actor, slug, Role::Admin)?;
        let agent = agents::find(connection, &access, agent)?;
        // Ids sort by creation.
        let connected = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM agent_tokens
             WHERE agent_id = ?1 AND id >= ?2 AND last_used_at IS NOT NULL)",
            (&agent.id, token),
            |row| row.get(0),
        )?;
        Ok((agent, connected))
    })
}

/// The workspaces where someone who has just signed in would do well to connect an agent first:
/// where none of theirs has. If they cannot create one, where nobody's has. Not one that is suspended,
/// which must not keep them from the others.
pub fn to_offer(app: &App, actor: &Actor, workspaces: &[Workspace]) -> Result<Vec<String>> {
    let mut offers = Vec::new();
    for workspace in workspaces {
        let slug = &workspace.slug;
        let admin = match workspaces::get(app, actor, slug) {
            Err(Error::Suspended(_)) => continue,
            access => access?.role >= Role::Admin,
        };
        let agents = all_agents(app, actor, slug)?;
        let connected = agents.iter().any(|agent| {
            agent.last_seen_at.is_some() && (!admin || actor.id() == Some(&agent.created_by))
        });
        if !connected {
            offers.push(slug.clone());
        }
    }
    Ok(offers)
}

/// Whether any agent of the workspace has ever connected.
pub fn any_connected(app: &App, actor: &Actor, slug: &str) -> Result<bool> {
    let agents = all_agents(app, actor, slug)?;
    Ok(agents.iter().any(|agent| agent.last_seen_at.is_some()))
}

/// `ana-agent`, or the first of `ana-agent-2`, `ana-agent-3`… that is free.
fn suggest(app: &App, actor: &Actor, taken: &[Agent]) -> String {
    let user = super::users::current(app, actor).ok().flatten();
    // Room for the rest in the 32 characters of a name.
    let owner = user.map(|user| user.username.chars().take(20).collect::<String>());
    let base = owner.map_or("agent".into(), |owner| format!("{owner}-agent"));
    let names = (2..).map(|n| format!("{base}-{n}"));
    std::iter::once(base.clone())
        .chain(names)
        .find(|name| !taken.iter().any(|agent| agent.name == *name))
        .unwrap_or(base)
}

fn all_agents(app: &App, actor: &Actor, slug: &str) -> Result<Vec<Agent>> {
    let mut page = PageRequest {
        limit: Some(100),
        cursor: None,
    };
    let mut all = Vec::new();
    loop {
        let list = agents::list(app, actor, slug, &page)?;
        all.extend(list.items);
        page.cursor = list.next_cursor;
        if page.cursor.is_none() {
            return Ok(all);
        }
    }
}

fn admins(app: &App, actor: &Actor, slug: &str) -> Result<Vec<Member>> {
    let mut page = PageRequest {
        limit: Some(100),
        cursor: None,
    };
    let mut admins = Vec::new();
    loop {
        let list = members::list(app, actor, slug, &page)?;
        admins.extend(list.items.into_iter().filter(|m| m.role == Role::Admin));
        page.cursor = list.next_cursor;
        if page.cursor.is_none() {
            return Ok(admins);
        }
    }
}
