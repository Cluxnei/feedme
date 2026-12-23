//! How agents use the instance, for its admins: which tools and commands, how they end and how long they
//! take, from which clients, and what comes of it on the boards. Counts only, and only in platform.db:
//! nothing of it is ever sent to anybody.
//!
//! - `Counting` keeps the calls of the last minute in memory, as `usage` does, and `flush` adds them to the
//!   database. What it takes has no place for a text: an operation and a reason are words of our own source
//!   (`&'static str`), and the one thing that others write, a client's name, is cleaned and cut (`Client`).
//! - `tally` counts what happened to cards and agents out of the events (`work`).
//! - `report` puts it together for /admin/overview and `feedme admin overview` (`report`).
//!
//! Requests, changes, limits and storage are in `usage`, and not counted twice here.

mod counting;
mod report;
mod work;

pub use counting::{Asker, Call, Client, Counting, Found, Outcome, flush};
pub(crate) use counting::{mcp_client, surface_name};
pub use report::{
    Active, Attention, ClientRow, DAYS, Day, Number, Old, OperationRow, Refused, Report, Steps,
    Unused, WorkRow, report,
};
pub use work::{BATCH, tally, tidy, today};

use crate::Result;
use crate::db::PlatformTx;

/// How long what has an agent's id is kept, as in `usage`.
pub const AGENT_DAYS_KEPT: i64 = super::usage::DAYS_KEPT;
/// And the counts of the instance and of its workspaces: a year, and a month to compare it with.
pub const DAYS_KEPT: i64 = 400;
/// After this long, the hours of a day are added up. A report of two weeks still compares whole hours.
const HOURS_KEPT_FOR_DAYS: i64 = 31;

/// Whose counts to delete.
#[derive(Debug, Clone, Copy)]
pub enum Whose<'a> {
    Workspace(&'a str),
    Agent(&'a str),
}

/// Deletes whatever here has the id of a workspace, its agents' included, or of an agent. For whoever
/// deletes one: call it in the same transaction. What is left names nobody.
pub fn forget(tx: &PlatformTx, whose: Whose) -> Result<()> {
    let (column, id, tables): (_, _, &[&str]) = match whose {
        Whose::Agent(id) => ("agent_id", id, &OF_AGENTS),
        Whose::Workspace(id) => ("workspace_id", id, &OF_WORKSPACES),
    };
    for table in tables {
        tx.execute(&format!("DELETE FROM {table} WHERE {column} = ?1"), [id])?;
    }
    Ok(())
}

const OF_AGENTS: [&str; 3] = [
    "overview_agent_refusals",
    "overview_agent_clients",
    "overview_agent_steps",
];
const OF_WORKSPACES: [&str; 5] = [
    "overview_agent_refusals",
    "overview_agent_clients",
    "overview_agent_steps",
    "overview_work",
    "overview_read",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::query_all;

    #[test]
    fn whatever_has_an_id_can_be_forgotten() {
        let folder = tempfile::tempdir().unwrap();
        let app = crate::App::open(crate::Config::new(folder.path().join("a.db"))).unwrap();
        let with = |column: &str| -> Vec<String> {
            let sql = "SELECT m.name FROM sqlite_schema m JOIN pragma_table_info(m.name) c
                       WHERE m.type = 'table' AND m.name LIKE 'overview\\_%' ESCAPE '\\' AND c.name = ?1
                       ORDER BY 1";
            app.platform_read(|db| query_all(db, sql, [column], |row| row.get(0)))
                .unwrap()
        };
        let sorted = |tables: &[&str]| {
            let mut tables: Vec<String> = tables.iter().map(ToString::to_string).collect();
            tables.sort();
            tables
        };
        assert_eq!(with("agent_id"), sorted(&OF_AGENTS));
        assert_eq!(with("workspace_id"), sorted(&OF_WORKSPACES));
        for whose in [Whose::Agent("a"), Whose::Workspace("w")] {
            app.platform_write(|tx| forget(tx, whose)).unwrap();
        }
    }
}
