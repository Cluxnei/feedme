//! Projects, and `--project` of the commands that take one.

use serde_json::{Value, json};
use ureq::http::Method;

use super::failure::Result;
use super::http::Client;
use super::output::{Output, lines, text};

/// `--project`, with a default for a folder or a session that works on one.
#[derive(Clone, clap::Args)]
pub struct Of {
    /// The project, by its slug or id. Only needed when there are several [env: FEEDME_PROJECT]
    #[arg(long)]
    project: Option<String>,
}

impl Of {
    /// What was said on this command, for one where a default would contradict what else it says.
    pub fn given(self) -> Option<String> {
        self.project
    }

    /// That, or the default.
    pub fn wanted(self) -> Option<String> {
        let default = || std::env::var("FEEDME_PROJECT").ok();
        self.project
            .or_else(default)
            .filter(|project| !project.is_empty())
    }

    /// `wanted`, unless one of these is an id: that says which project by itself.
    pub fn wanted_with(self, others: &[&Option<String>]) -> Option<String> {
        match others
            .iter()
            .any(|other| other.as_deref().is_some_and(is_id))
        {
            true => self.given(),
            false => self.wanted(),
        }
    }
}

fn is_id(reference: &str) -> bool {
    uuid::Uuid::try_parse(reference).is_ok()
}

/// Adds a field that a server from before there were projects does not know, only if it is asked for.
pub fn put(body: &mut Value, project: Option<String>) {
    if let Some(project) = project {
        body["project"] = project.into();
    }
}

/// What to call a board in the address of a request: a name may be of a board in each project, and an id is not.
pub fn board_in(client: &Client, of: Of, board: String) -> Result<String> {
    if is_id(&board) {
        return Ok(board);
    }
    let Some(project) = of.wanted() else {
        return Ok(board);
    };
    let query = [("project", project)];
    let found = client.ask(Method::GET, &["boards", &board], &query, None)?;
    Ok(text(&found, "/id").to_owned())
}

#[derive(clap::Subcommand)]
pub enum Command {
    /// List the projects, in the order in which they were made
    List {
        /// The archived projects instead
        #[arg(long)]
        archived: bool,
    },
    /// Show one, by slug or id
    Show { project: String },
    /// Create a project, with a board of its own
    Create {
        name: String,
        /// Its name in addresses and commands [default: made from the name]
        #[arg(long)]
        slug: Option<String>,
        /// Of its cards' keys: 1 to 6 letters or digits [default: made from the slug]
        #[arg(long)]
        prefix: Option<String>,
    },
    /// Change a project's name, its slug, or both. The old slug stops working
    Rename {
        project: String,
        #[arg(required_unless_present = "slug")]
        name: Option<String>,
        #[arg(long)]
        slug: Option<String>,
    },
    /// Archive a project, with its boards, pages and canvases. Not while an agent holds one of its cards
    Archive { project: String },
    /// Bring back an archived project, with what was archived along with it
    Unarchive { project: String },
}

pub fn run(command: Command, client: &Client, output: Output) -> Result<()> {
    let change =
        |project: &str, patch: Value| client.send(Method::PATCH, &["projects", project], patch);
    let project = match command {
        Command::List { archived } => {
            let query = archived.then(|| ("archived", "true".to_owned()));
            let query: Vec<_> = query.into_iter().collect();
            let list = client.ask(Method::GET, &["projects"], &query, None)?;
            output.show(&list, |list| lines(list, "no projects", describe));
            return Ok(());
        }
        Command::Show { project } => client.fetch(&["projects", &project])?,
        Command::Create { name, slug, prefix } => {
            let new = json!({ "name": name, "slug": slug, "card_prefix": prefix });
            client.send(Method::POST, &["projects"], new)?
        }
        Command::Rename {
            project,
            name,
            slug,
        } => change(&project, json!({ "name": name, "slug": slug }))?,
        Command::Archive { project } => change(&project, json!({ "archived": true }))?,
        Command::Unarchive { project } => change(&project, json!({ "archived": false }))?,
    };
    output.show(&project, describe);
    Ok(())
}

/// `site: Site, cards SITE-…`
fn describe(project: &Value) -> String {
    let archived = match project["archived_at"].is_string() {
        true => " (archived)",
        false => "",
    };
    let (slug, name) = (text(project, "/slug"), text(project, "/name"));
    format!(
        "{slug}: {name}{archived}, cards {}-…",
        text(project, "/card_prefix")
    )
}
