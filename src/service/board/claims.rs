//! Claims: which agent is working on a card, for as long as it says it still is.
//!
//! Writes go through one immediate transaction at a time, in this process and in any other, so what
//! `claim` reads cannot change before it writes: two agents never get the same card.

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::boards::Column;
use super::cards::{self, Card, Named};
use super::{Kind, boards, change};
use crate::db::WriteTx;
use crate::service::access::{Access, Actor, Role};
use crate::service::events::{NewEvent, append};
use crate::service::projects::{self, Projects};
use crate::service::query_all;
use crate::service::upkeep::{self, What};
use crate::time::Timestamp;
use crate::{App, Error, Result};

pub const DEFAULT_LEASE: i64 = 15 * 60;
/// Long enough to be renewed by something slow; short enough to not lose a day to a dead agent.
pub const LEASE_BOUNDS: std::ops::RangeInclusive<i64> = 60..=4 * 60 * 60;

#[derive(Debug, Clone, Serialize)]
pub struct Claim {
    pub agent: Named,
    pub claimed_at: Timestamp,
    /// When it ends unless it is renewed.
    pub expires_at: Timestamp,
    /// What each renewal gives, counted from then.
    pub lease_seconds: i64,
    #[serde(skip)]
    pub expiry_logged: bool,
}

impl Claim {
    /// When the agent claimed the card or last renewed the claim. A renewal writes the lease and the
    /// end that it gives together, so this holds when the lease changes too.
    pub fn last_sign(&self) -> Timestamp {
        self.expires_at.plus_seconds(-self.lease_seconds)
    }
}

fn check_lease(seconds: i64) -> Result<i64> {
    if LEASE_BOUNDS.contains(&seconds) {
        return Ok(seconds);
    }
    let (min, max) = LEASE_BOUNDS.into_inner();
    Err(Error::invalid(
        "lease_seconds",
        format!("must be from {min} to {max}"),
    ))
}

fn agent_id(actor: &Actor) -> Result<&str> {
    match actor {
        Actor::Agent { id } => Ok(id),
        _ => Err(Error::Forbidden("only agents claim cards".into())),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimRequest {
    /// This card. None takes the next ready one, which `label`, `project` and `board` narrow.
    pub card: Option<String>,
    pub label: Option<String>,
    /// By id or slug. With several projects, this or `board` has to be given to be handed a card.
    pub project: Option<String>,
    pub board: Option<String>,
    pub lease_seconds: Option<i64>,
}

/// Claims a card for the calling agent, moving it to the board's first `doing` column if it is in a
/// `todo` one. None if no card is ready. Claiming a card that it holds already renews the claim, so
/// a call whose answer was lost can be repeated.
pub fn claim(app: &App, actor: &Actor, slug: &str, request: ClaimRequest) -> Result<Option<Card>> {
    change(app, actor, slug, |tx, access| {
        let agent = agent_id(actor)?;
        let lease = check_lease(request.lease_seconds.unwrap_or(DEFAULT_LEASE))?;
        let card = match &request.card {
            Some(card) => {
                if request.label.is_some() || request.project.is_some() || request.board.is_some() {
                    return Err(Error::BadRequest(
                        "label, project and board choose the next card: leave them out with card"
                            .into(),
                    ));
                }
                let card = cards::find(tx, access, card)?;
                if card
                    .claim
                    .as_ref()
                    .is_some_and(|claim| claim.agent.id == agent)
                {
                    renew(tx, &card, lease)?;
                    return cards::find(tx, access, &card.id).map(Some);
                }
                check_claimable(&card)?;
                card
            }
            None => {
                let projects = Projects::of(tx, access)?;
                let project = request.project.as_deref();
                let (project, board) = match &request.board {
                    None => {
                        let choices = || boards::choices(tx, &projects);
                        (Some(projects.to_put_in(project, choices)?.id), None)
                    }
                    Some(board) => {
                        let project = project.map(|one| projects.find(one)).transpose()?;
                        let board = boards::find(tx, &projects, project.as_ref(), board)?;
                        (None, Some(board.id))
                    }
                };
                let from = (project.as_deref(), board.as_deref());
                let label = request.label.as_deref();
                match cards::next_ready(app, tx, access, agent, from, label)? {
                    None => return Ok(None),
                    Some(id) => cards::find(tx, access, &id)?,
                }
            }
        };

        log_lapsed(tx, access, &card)?;
        // Whatever is there expired. Had it not, the primary key would refuse the insert.
        tx.execute(
            "DELETE FROM card_claims WHERE card_id = ?1 AND expires_at <= ?2",
            (&card.id, Timestamp::now()),
        )?;
        let now = Timestamp::now();
        let expires_at = now.plus_seconds(lease);
        tx.execute(
            "INSERT INTO card_claims (card_id, agent_id, claimed_at, lease_seconds, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            (&card.id, agent, now, lease, expires_at),
        )?;
        let mut more = json!({ "lease_seconds": lease, "expires_at": expires_at });
        let moves = card.column.kind == Kind::Todo;
        if moves {
            let column = boards::first_column(tx, &card.board.id, Kind::Doing)?;
            cards::move_to(tx, access, &card, &column, None)?;
            more["from"] = card.column.name.clone().into();
            more["to"] = column.name.into();
            // For `put_back`.
            more["from_id"] = card.column.id.clone().into();
            more["to_id"] = column.id.into();
            more["from_position"] = card.position.into();
        }
        card.record(tx, access, "claimed", more)?;
        cards::touch(tx, &card.id, moves)?;
        cards::find(tx, access, &card.id).map(Some)
    })
}

/// Why nobody works on this card any more, if so.
fn over(card: &Card) -> Option<String> {
    if card.archived_at.is_some() {
        Some(format!("{} is archived", card.key))
    } else if card.column.kind == Kind::Done {
        Some(format!("{} is done", card.key))
    } else {
        None
    }
}

fn check_claimable(card: &Card) -> Result<()> {
    let key = &card.key;
    let refusal = if let Some(claim) = &card.claim {
        held_by(card, claim)
    } else if let Some(over) = over(card) {
        over
    } else if card.project.archived {
        return Err(projects::Refusal::Archived(card.project.slug.clone()).into());
    } else if card.board_archived {
        return Err(boards::Refusal::BoardArchived.into());
    } else if !card.ready {
        let blockers: Vec<&str> = card
            .pending_blockers()
            .map(|link| link.key.as_str())
            .collect();
        format!("{key} is blocked by {}", blockers.join(", "))
    } else {
        return Ok(());
    };
    Err(Error::Conflict(refusal))
}

fn held_by(card: &Card, claim: &Claim) -> String {
    format!(
        "{} is claimed by {} until {}",
        card.key,
        claim.agent.name,
        claim.expires_at.rfc3339()
    )
}

fn renew(tx: &WriteTx, card: &Card, lease: i64) -> Result<()> {
    tx.execute(
        "UPDATE card_claims SET lease_seconds = ?1, expires_at = ?2 WHERE card_id = ?3",
        (lease, Timestamp::now().plus_seconds(lease), &card.id),
    )?;
    Ok(())
}

/// The active claim of the calling agent on this card, or why there is none.
fn held<'c>(card: &'c Card, agent: &str) -> Result<&'c Claim> {
    let refusal = match (&card.claim, &card.expired_claim) {
        (Some(claim), _) if claim.agent.id == agent => return Ok(claim),
        (Some(claim), _) => held_by(card, claim),
        // Claiming it again, as the others say to, would be refused with the same words.
        _ if let Some(over) = over(card) => over,
        (None, Some(claim)) if claim.agent.id == agent => format!(
            "your claim on {} expired at {}: claim it again",
            card.key,
            claim.expires_at.rfc3339()
        ),
        _ => format!("you have no claim on {}", card.key),
    };
    Err(Error::Conflict(refusal))
}

/// Renews the caller's claim: it ends `lease_seconds` from now, or as long as it was given before.
/// Not an event, since nothing that people follow changes.
pub fn heartbeat(
    app: &App,
    actor: &Actor,
    slug: &str,
    card: &str,
    lease_seconds: Option<i64>,
) -> Result<Claim> {
    change(app, actor, slug, |tx, access| {
        let agent = agent_id(actor)?;
        let card = cards::find(tx, access, card)?;
        let claim = held(&card, agent)?;
        renew(
            tx,
            &card,
            check_lease(lease_seconds.unwrap_or(claim.lease_seconds))?,
        )?;
        let card = cards::find(tx, access, &card.id)?;
        card.claim.ok_or(Error::NotFound("claim"))
    })
}

/// Ends a claim, for anyone to take the card: the caller's own, or, for an admin, anybody's. The card goes
/// back to where it was claimed from, if the claim is what moved it (see `put_back`).
pub fn release(app: &App, actor: &Actor, slug: &str, card: &str) -> Result<Card> {
    change(app, actor, slug, |tx, access| {
        let card = cards::find(tx, access, card)?;
        if access.role < Role::Admin {
            held(&card, agent_id(actor)?)?;
        } else if card.claim.is_none() {
            return Err(Error::Conflict(format!("{} is not claimed", card.key)));
        }
        let_go(tx, access, &card)?;
        cards::find(tx, access, &card.id)
    })
}

/// Releases the active claim of a card that is found, and puts the card back.
fn let_go(tx: &WriteTx, access: &Access, card: &Card) -> Result<()> {
    let Some(claim) = &card.claim else {
        return Ok(());
    };
    let back = put_back(tx, access, card, claim)?;
    end(tx, access, card, false)?;
    let mut more = json!({ "agent": claim.agent.name, "agent_id": claim.agent.id });
    if let Some(column) = &back {
        more["from"] = card.column.name.clone().into();
        more["to"] = column.name.clone().into();
    }
    card.record(tx, access, "released", more)?;
    cards::touch(tx, &card.id, back.is_some())
}

/// The last event of a card that says where it was put.
const LAST_PLACED: &str = "
    SELECT actor_id, payload ->> 'from_id', payload ->> 'to_id', payload ->> 'from_position'
    FROM events
    WHERE project_id = ?1 AND subject_id = ?2 AND verb IN ('claimed', 'moved', 'completed')
    ORDER BY id DESC LIMIT 1";

/// Moves a card to the column and the place that its claim took it from, and says which. Not if it was in a
/// `doing` column already, nor if it was moved since, nor if that column is gone or no longer a `todo` one.
/// What the claim did is in its event, by id: a column may have another name by now.
fn put_back(tx: &WriteTx, access: &Access, card: &Card, claim: &Claim) -> Result<Option<Column>> {
    let last = tx
        .prepare_cached(LAST_PLACED)?
        .query_row((access.workspace_id(), &card.id), |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<i64>>(3)?,
            ))
        })
        .optional()?;
    let Some((Some(by), Some(from), Some(to), Some(position))) = last else {
        return Ok(None);
    };
    if by != claim.agent.id || to != card.column.id {
        return Ok(None);
    }
    let column = match boards::find_column(tx, &card.board.id, &from) {
        Ok(column) if column.id == from && column.kind == Kind::Todo => column,
        Ok(_) | Err(Error::NotFound(_) | Error::Invalid { .. }) => return Ok(None),
        Err(error) => return Err(error),
    };
    cards::put_at(tx, card, &column, position)?;
    Ok(Some(column))
}

/// Ends the caller's claim and moves the card to the board's first `done` column.
pub fn complete(app: &App, actor: &Actor, slug: &str, card: &str) -> Result<Card> {
    change(app, actor, slug, |tx, access| {
        let card = cards::find(tx, access, card)?;
        held(&card, agent_id(actor)?)?;
        let column = boards::first_column(tx, &card.board.id, Kind::Done)?;
        end(tx, access, &card, false)?;
        cards::move_to(tx, access, &card, &column, None)?;
        card.record(tx, access, "completed", cards::from_to(&card, &column))?;
        cards::touch(tx, &card.id, true)?;
        cards::find(tx, access, &card.id)
    })
}

/// Refuses a change to `what` of a card that another agent is working on.
pub(super) fn refuse_others(access: &Access, card: &Card, what: &str) -> Result<()> {
    match &card.claim {
        Some(claim) if access.actor.id() != Some(claim.agent.id.as_str()) => {
            Err(Error::Conflict(format!(
                "{}, and only the holder changes its {what}: comment on it, or have an admin \
                 release it",
                held_by(card, claim)
            )))
        }
        _ => Ok(()),
    }
}

/// Forgets the card's claim, active or expired. `record` tells the log of an active one's release;
/// leave it out where another event says as much.
pub(super) fn end(tx: &WriteTx, access: &Access, card: &Card, record: bool) -> Result<()> {
    log_lapsed(tx, access, card)?;
    tx.execute("DELETE FROM card_claims WHERE card_id = ?1", [&card.id])?;
    if record && let Some(claim) = &card.claim {
        let more = json!({ "agent": claim.agent.name, "agent_id": claim.agent.id });
        card.record(tx, access, "released", more)?;
    }
    Ok(())
}

fn keys_held(connection: &Connection, access: &Access, agent_id: &str) -> Result<Vec<String>> {
    query_all(
        connection,
        "SELECT c.key FROM card_claims cl JOIN cards c ON c.id = cl.card_id
         WHERE c.project_id = ?1 AND cl.agent_id = ?2 AND cl.expires_at > ?3 ORDER BY c.id",
        (access.workspace_id(), agent_id, Timestamp::now()),
        |row| row.get(0),
    )
}

/// The keys of the cards that an agent of the workspace, by its id, is working on.
pub fn cards_held(app: &App, actor: &Actor, slug: &str, agent_id: &str) -> Result<Vec<String>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        keys_held(connection, access, agent_id)
    })
}

/// A card that an agent is at work on.
pub struct Working {
    pub agent: Named,
    pub key: String,
    pub title: String,
    pub claimed_at: Timestamp,
    /// `Claim::last_sign`
    pub last_sign: Timestamp,
}

/// From the claims that may still hold, however many cards there are.
const WORKING: &str =
    "SELECT a.id, a.name, c.key, c.title, cl.claimed_at, cl.expires_at - cl.lease_seconds * 1000
     FROM card_claims cl
     CROSS JOIN cards c ON c.id = cl.card_id
     JOIN actors a ON a.id = cl.agent_id
     WHERE cl.expiry_logged = 0 AND cl.expires_at > ?1 AND c.project_id = ?2
     ORDER BY cl.claimed_at, c.id LIMIT ?3";

/// What the agents of a workspace are working on now, the longest held first. The first `limit` of it.
pub fn working(app: &App, actor: &Actor, slug: &str, limit: usize) -> Result<Vec<Working>> {
    app.read(actor, slug, Role::Viewer, |connection, access| {
        let of = (Timestamp::now(), access.workspace_id(), limit as i64);
        query_all(connection, WORKING, of, |row| {
            Ok(Working {
                agent: Named {
                    id: row.get(0)?,
                    name: row.get(1)?,
                },
                key: row.get(2)?,
                title: row.get(3)?,
                claimed_at: row.get(4)?,
                last_sign: row.get(5)?,
            })
        })
    })
}

/// Lets go of every card that an agent of the workspace holds, as the actor of `access`, and returns their
/// keys.
pub(in crate::service) fn release_all(
    tx: &WriteTx,
    access: &Access,
    agent_id: &str,
) -> Result<Vec<String>> {
    let held = keys_held(tx, access, agent_id)?;
    for key in &held {
        let card = cards::find(tx, access, key)?;
        let_go(tx, access, &card)?;
    }
    Ok(held)
}

/// For before the card's claim is deleted: it may have run out after `open` logged the others.
fn log_lapsed(tx: &WriteTx, access: &Access, card: &Card) -> Result<()> {
    if card.expired_claim.is_some() {
        log_expired_in(tx, access.workspace_id())?;
    }
    Ok(())
}

/// Records the expiries that no event tells of yet, each once. The event is the agent's: it is the
/// one that let go. `expired_at` in the payload is when; the event itself may come later.
pub(in crate::service) fn log_expired_in(tx: &WriteTx, project_id: &str) -> Result<usize> {
    let expired = query_all(
        tx,
        "SELECT c.id, c.key, c.title, cl.agent_id, cl.expires_at
         FROM card_claims cl JOIN cards c ON c.id = cl.card_id
         WHERE cl.expiry_logged = 0 AND cl.expires_at <= ?1 AND c.project_id = ?2
         ORDER BY cl.expires_at",
        (Timestamp::now(), project_id),
        |row| {
            let payload = json!({
                "key": row.get::<_, String>(1)?,
                "title": row.get::<_, String>(2)?,
                "expired_at": row.get::<_, Timestamp>(4)?,
            });
            let agent = Actor::agent(row.get::<_, String>(3)?);
            Ok((row.get::<_, String>(0)?, agent, payload))
        },
    )?;
    let count = expired.len();
    for (card_id, agent, payload) in expired {
        tx.execute(
            "UPDATE card_claims SET expiry_logged = 1 WHERE card_id = ?1",
            [&card_id],
        )?;
        let event = NewEvent {
            verb: "claim_expired",
            subject_type: "card",
            subject_id: &card_id,
            payload,
        };
        append(tx, project_id, &agent, event, Timestamp::now())?;
    }
    Ok(count)
}

/// Writes the pending expiry events of every workspace, so that open pages and streams hear of them
/// at once. The server calls it every few seconds. Nothing but that promptness depends on it, and it
/// acts for nobody, which is why it takes no actor.
pub fn log_expired(app: &App) -> Result<usize> {
    let mut logged = 0;
    for workspace in upkeep::round(app, upkeep::due(app, What::Claims)?) {
        match app.upkeep_write(&workspace, |tx| log_expired_in(tx, &workspace)) {
            Ok(count) => logged += count,
            // The others' are logged all the same.
            Err(error) => tracing::warn!("cannot log expired claims of {workspace}: {error}"),
        }
    }
    Ok(logged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{plan, plan_of};

    #[test]
    fn who_works_is_read_from_the_claims_that_hold() {
        let plan = plan_of(WORKING);
        assert!(
            plan.contains("cl USING INDEX card_claims_to_expire"),
            "{plan}"
        );
        assert!(plan.contains("SEARCH c "), "{plan}");
    }

    #[test]
    fn where_a_card_was_is_read_from_its_own_events() {
        let last = plan(LAST_PLACED, ("w", "c"));
        assert!(
            last.contains("events_by_subject (project_id=? AND subject_id=?)"),
            "{last}"
        );
        assert!(!last.contains("TEMP B-TREE"), "{last}");
    }
}
