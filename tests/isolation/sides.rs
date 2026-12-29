//! Two sides that must not see each other, `heron` and `zebra`, with the same things in both, and
//! copies of them for tests to change. Today a side is a workspace.
//!
//! For what has another border, such as two projects of one workspace, seed two sides on it and
//! give them to the same checks: nothing outside this file knows what a side is made of, except that
//! `ws` in a path is its name.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::sync::Arc;

use axum::Router;
use feedme::service::attachments::{self, Owner, Upload};
use feedme::service::audit::Via;
use feedme::service::board::boards::{self, NewColumn};
use feedme::service::board::cards::{self, CardPatch, NewCard};
use feedme::service::board::claims::{self, ClaimRequest};
use feedme::service::board::{Kind, Priority, comments, frames as card_frames, pages};
use feedme::service::canvas::comments::{self as frame_comments, NewComment};
use feedme::service::canvas::frames::{self, FramePatch, NewFrame};
use feedme::service::canvas::versions::{self, Publish};
use feedme::service::canvas::{self, CanvasPatch, NewCanvas};
use feedme::service::projects::{self, NewProject, ProjectPatch};
use feedme::service::reports::{self, NewReport, What};
pub use feedme::service::suspensions::Kind as SubjectKind;
use feedme::service::suspensions::{self, NewSuspension};
use feedme::service::wiki::{self, Edit, NewPage, Place};
use feedme::service::{
    Actor, Role, agents, auth, codes, events, members, tokens, users, workspaces,
};
use feedme::{App, Config, Language, http};
use rusqlite::types::ValueRef;
use tempfile::TempDir;

use crate::common::PASSWORD;

/// In the texts of both sides, never in a request: whatever shows it shows content.
pub const SECRET: &str = "secret";

/// Who asks.
#[derive(Debug, Clone)]
pub struct Caller {
    pub name: String,
    pub credential: Credential,
    /// What the pages of somebody who is on both sides say of the other, in lower case.
    pub may_see: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum Credential {
    Token(String),
    Session(String),
}

impl Caller {
    fn new(name: &str, credential: Credential) -> Self {
        Self {
            name: name.into(),
            credential,
            may_see: Vec::new(),
        }
    }

    pub fn token(name: &str, secret: &str) -> Self {
        Self::new(name, Credential::Token(secret.into()))
    }

    pub fn session(name: &str, secret: &str) -> Self {
        Self::new(name, Credential::Session(secret.into()))
    }
}

pub struct Side {
    /// Its workspace's slug, in the name of everything on it, and the prefix of its cards.
    pub word: &'static str,
    /// Of the same length and first letter, which an avatar shows, and in nothing: `twin`.
    absent: &'static str,
    /// What there is on it to name, by what `meaning` calls it.
    pub ids: BTreeMap<&'static str, String>,
    /// Agents and people, by role.
    pub agents: BTreeMap<&'static str, Caller>,
    pub people: BTreeMap<&'static str, Caller>,
    /// Where its lists go on, one of each kind.
    pub cursors: Vec<String>,
    /// The ids and the tokens' beginnings in its rows, and in no others.
    pub marks: BTreeSet<String>,
    pub admin: Actor,
}

impl Side {
    pub fn id(&self, name: &str) -> &str {
        let found = self.ids.get(name);
        found.unwrap_or_else(|| panic!("no {name} in tests/isolation/sides.rs"))
    }

    /// The same text about things that do not exist: each name and id of this side becomes one that is
    /// on neither, of the same shape and length.
    pub fn twin(&self, text: &str) -> String {
        let capital = |word: &str| word[..1].to_uppercase() + &word[1..];
        let mut out = text
            .replace(self.word, self.absent)
            .replace(&capital(self.word), &capital(self.absent))
            .replace(&self.word.to_uppercase(), &self.absent.to_uppercase());
        // The prefix that a project gets out of its name, which who asks has just written: the word's first letters.
        let prefix = |word: &str| word[..3].to_uppercase();
        for end in ["\"", "-"] {
            let of = |word: &str| format!("{}{end}", prefix(word));
            out = out.replace(&of(self.word), &of(self.absent));
        }
        for mark in &self.marks {
            if out.contains(mark.as_str()) {
                out = out.replace(mark.as_str(), &other_id(mark));
            }
        }
        out
    }
}

/// Another id beside this one: only its random end differs, so that it sorts the same.
fn other_id(id: &str) -> String {
    let (head, tail) = id.split_at(id.len() - 8);
    let turn = |c: char| match c.to_digit(16) {
        Some(digit) => char::from_digit(digit ^ 5, 16).unwrap(),
        None => c,
    };
    head.to_owned() + &tail.chars().map(turn).collect::<String>()
}

/// Both sides, and people who are on both, on neither or no longer there. Made once; tests work on
/// copies of its directory.
pub struct Template {
    dir: TempDir,
    /// The same, after a lot more has happened on `other`.
    busy: TempDir,
    pub own: Side,
    pub other: Side,
    /// A member of both.
    pub both: Caller,
    /// Of `own`, and once of `other`.
    pub moved: Caller,
    /// Accounts and tokens that open nothing on `own`: removed from it, an instance admin outside it.
    pub outside: Vec<Caller>,
    /// Credentials that are no longer good, and were an admin's of `own`.
    pub dead: Vec<Caller>,
    /// An admin of `own` and an agent of theirs, suspended by whoever runs the server.
    pub suspended: Vec<Caller>,
    /// An admin of the instance, who is on neither side.
    pub superadmin: Caller,
    /// Every id and secret there is, to tell them from the ones that an answer makes.
    pub known: HashSet<String>,
    /// The database files that hold only `other`, if it has its own.
    pub apart: BTreeSet<String>,
    rows: Arc<Rows>,
    busy_rows: Arc<Rows>,
}

const DATABASE: &str = "test.db";

fn open(dir: &Path) -> App {
    App::open(Config::new(dir.join(DATABASE))).unwrap()
}

impl Template {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let app = open(dir.path());
        // Not the same on both, so that knowing somebody's name opens nothing.
        let password = |name: &str| match name.starts_with("zebra") {
            true => format!("another {PASSWORD}"),
            false => PASSWORD.to_owned(),
        };
        let user = |name: &str, display: &str, is_admin| {
            let new = users::NewUser {
                username: name.into(),
                display_name: Some(display.into()),
                password: password(name),
                is_admin,
            };
            users::create(&app, &Actor::System, new).unwrap().id
        };
        let enter = |name: &str| {
            let secret = auth::log_in(&app, name, &password(name), "test").unwrap();
            Caller::session(name, &secret)
        };
        // Creates both, and so is an admin of both.
        let founder = Actor::user(user("founder", "Founder", true));
        let [both_id, left_id, halted_id] =
            ["both", "left", "halted"].map(|name| Actor::user(user(name, name, false)));
        for name in ["moved", "patron", "asleep"] {
            user(name, name, name == "patron");
        }
        let join = |ws: &str, name: &str, role| {
            members::set(&app, &founder, ws, name, role).unwrap();
        };

        let mut by_both = None;
        let mut sides = [("heron", "hinny"), ("zebra", "zorse")].map(|(word, absent)| {
            let before = Rows::read(dir.path());
            let name = |role: &str| format!("{word}-{role}");
            let capital = word[..1].to_uppercase() + &word[1..];
            let workspace = format!("{capital} Workspace");
            workspaces::create(&app, &founder, word, &workspace, Language::English).unwrap();
            let mut people = BTreeMap::new();
            let mut admin = founder.clone();
            for (role, as_role) in ROLES {
                let id = user(&name(role), &format!("{capital} {role}"), false);
                join(word, &name(role), as_role);
                if role == "admin" {
                    admin = Actor::user(id);
                }
                people.insert(role, enter(&name(role)));
            }
            for name in ["both", "moved", "left"] {
                join(word, name, Role::Member);
            }
            let mut side = Side {
                word,
                absent,
                ids: BTreeMap::new(),
                agents: BTreeMap::new(),
                people,
                cursors: Vec::new(),
                marks: BTreeSet::new(),
                admin,
            };
            seed(&app, &mut side);
            if word == "zebra" {
                // Somebody of both answers for an agent here, which is at work.
                join(word, "both", Role::Admin);
                let (agent, token) = agent_of(&app, &both_id, word, "by-both", Role::Member);
                auth::authenticate(&app, &auth::Credential::Token(token.clone())).unwrap();
                codes::create(&app, &both_id, word, &agent).unwrap();
                by_both = Some(Caller::token("zebra-by-both", &token));
                let request = ClaimRequest {
                    card: Some(side.id("card_by_both").into()),
                    ..ClaimRequest::default()
                };
                claims::claim(&app, &Actor::agent(agent), word, request).unwrap();
            }
            let after = Rows::read(dir.path());
            side.marks = after.without(&before).marks();
            side
        });
        // Theirs, which stops with them.
        join("heron", "left", Role::Admin);
        let (_, orphan) = agent_of(&app, &left_id, "heron", "orphan", Role::Admin);
        // Seeded by the ones who still were there.
        members::remove(&app, &founder, "zebra", "moved").unwrap();
        members::remove(&app, &founder, "heron", "left").unwrap();
        members::remove(&app, &founder, "zebra", "left").unwrap();
        let shared: BTreeSet<_> = sides[0]
            .marks
            .intersection(&sides[1].marks)
            .cloned()
            .collect();
        for side in &mut sides {
            side.marks.retain(|mark| !shared.contains(mark));
        }
        let [own, other] = sides;

        join("heron", "asleep", Role::Admin);
        let mut outside = vec![enter("left"), enter("patron"), enter("zebra-admin")];
        // Its person is on this side too. It is not.
        outside.extend(by_both);
        let superadmin = outside[1].clone();
        join("heron", "halted", Role::Admin);
        let (_, halted) = agent_of(&app, &halted_id, "heron", "halted", Role::Admin);
        let suspended = vec![enter("halted"), Caller::token("heron-halted", &halted)];
        suspend(&app, &founder, SubjectKind::User, "halted");
        let mut dead = vec![enter("asleep"), Caller::token("heron-orphan", &orphan)];
        for name in ["revoked", "retired"] {
            let (agent, secret) = agent(&app, &own, name, Role::Admin);
            if name == "revoked" {
                let token = &tokens::list(&app, &own.admin, own.word, &agent, &Default::default());
                let token = &token.as_ref().unwrap().items[0].id;
                tokens::revoke(&app, &own.admin, own.word, &agent, token).unwrap();
            } else {
                agents::deactivate(&app, &own.admin, own.word, &agent).unwrap();
            }
            dead.push(Caller::token(name, &secret));
        }
        let mut both = enter("both");
        // The switcher.
        both.may_see = vec![
            format!("/w/{}/board", other.word),
            format!("{} workspace", other.word),
            format!("\"muted\">{}<", other.word),
        ];
        let moved = enter("moved");
        drop(app);
        // What only time does.
        update(
            dir.path(),
            "sessions",
            "UPDATE sessions SET expires_at = 1000 WHERE user_id =
                 (SELECT id FROM users WHERE username = 'asleep')",
        );
        // Used in a while, or it would be written again after a minute.
        update(
            dir.path(),
            "agent_tokens",
            "UPDATE agent_tokens SET last_used_at = last_used_at + 86400000",
        );
        for side in [&own, &other] {
            // Without an event yet, so that the next write to the board has it to log.
            let sql = format!(
                "UPDATE card_claims SET expires_at = 1000 WHERE card_id = '{}'",
                side.id("lapsed_id")
            );
            update(dir.path(), "card_claims", &sql);
        }
        let rows = Rows::read(dir.path());
        let mut known: HashSet<String> = rows.marks().into_iter().collect();
        for side in [&own, &other] {
            known.extend(side.marks.iter().map(|mark| other_id(mark)));
        }
        let files = |side: &Side| -> BTreeSet<String> {
            let has = |text: &str| {
                text.contains(side.word) || side.marks.iter().any(|mark| text.contains(mark))
            };
            let rows = rows.0.iter().filter(|(_, text)| has(text));
            rows.map(|(file, _)| file.clone()).collect()
        };
        let busy = tempfile::tempdir().unwrap();
        copy_files(dir.path(), busy.path());
        more(&open(busy.path()), &other);
        let busy_rows = Arc::new(Rows::read(busy.path()));
        let apart = files(&other).difference(&files(&own)).cloned().collect();
        Self {
            dir,
            busy,
            busy_rows,
            apart,
            own,
            other,
            both,
            moved,
            outside,
            dead,
            suspended,
            superadmin,
            known,
            rows: Arc::new(rows),
        }
    }

    pub fn copy(&self) -> Copy {
        Copy::of(self.dir.path(), &self.rows, |_| {})
    }

    /// With room for so many bytes of files on each side.
    pub fn copy_with_room(&self, bytes: u64) -> Copy {
        Copy::of(self.dir.path(), &self.rows, |config| {
            config.max_files_total = bytes;
        })
    }

    pub fn busy_copy(&self) -> Copy {
        Copy::of(self.busy.path(), &self.busy_rows, |_| {})
    }
}

fn copy_files(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.path().is_dir() {
            std::fs::create_dir(&to).unwrap();
            copy_files(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), &to).unwrap();
        }
    }
}

const ROLES: [(&str, Role); 3] = [
    ("admin", Role::Admin),
    ("member", Role::Member),
    ("viewer", Role::Viewer),
];

fn agent(app: &App, side: &Side, name: &str, role: Role) -> (String, String) {
    agent_of(app, &side.admin, side.word, name, role)
}

/// Its id and its token.
fn agent_of(app: &App, admin: &Actor, word: &str, name: &str, role: Role) -> (String, String) {
    let name = format!("{word}-{name}");
    let agent = agents::create(app, admin, word, &name, role).unwrap();
    let label = format!("{word} label");
    let token = tokens::create(app, admin, word, &name, &label).unwrap();
    (agent.id, token.secret)
}

pub fn suspend(app: &App, by: &Actor, kind: SubjectKind, name: &str) {
    let new = NewSuspension {
        shown: None,
        reason: "spam".into(),
        note: None,
        until: None,
        ban: false,
    };
    suspensions::suspend(app, by, Via::Cli, kind, name, new).unwrap();
}

/// Of another colour on each side. One wider than 320 has a small copy.
pub fn image(word: &str, width: u32) -> Vec<u8> {
    let red = word.bytes().next().unwrap();
    let image = image::RgbImage::from_fn(width, 20, |x, y| image::Rgb([red, x as u8, y as u8]));
    let mut bytes = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    bytes
}

/// One of everything, the same on each side.
fn seed(app: &App, side: &mut Side) {
    let word = side.word;
    let capital = word[..1].to_uppercase() + &word[1..];
    let person = side.admin.clone();
    let mut ids = BTreeMap::new();
    let mut put = |name, value: &str| {
        ids.insert(name, value.to_owned());
    };
    put("workspace", word);
    let access = workspaces::get(app, &person, word).unwrap();
    put("workspace_id", &access.workspace.id);
    put("workspace_name", &access.workspace.name);
    let viewer = format!("{word}-viewer");
    put("user", &viewer);
    let member = members::list(app, &person, word, &Default::default()).unwrap();
    let member = member
        .items
        .iter()
        .find(|one| one.username == viewer)
        .unwrap();
    put("user_id", &member.user_id);
    put("user_name", &member.display_name);

    // Agents: each role, and one that is only there to be managed.
    let mut actors = BTreeMap::new();
    for (role, as_role) in ROLES {
        let (id, secret) = agent(app, side, role, as_role);
        let name = format!("{word}-{role}");
        side.agents.insert(role, Caller::token(&name, &secret));
        // Its first request writes that it came. Here, so that none of the tests' does.
        auth::authenticate(app, &auth::Credential::Token(secret)).unwrap();
        actors.insert(role, Actor::agent(id));
    }
    let (agent_id, _) = agent(app, side, "spare", Role::Member);
    put("agent", &format!("{word}-spare"));
    put("agent_id", &agent_id);
    put("agent_admin_id", actors["admin"].id().unwrap());
    let token = tokens::list(app, &person, word, &agent_id, &Default::default()).unwrap();
    put("token", &token.items[0].id);
    put("token_prefix", &token.items[0].prefix);
    let code = codes::create(app, &person, word, &agent_id).unwrap();
    put("code", &code.code);
    let bot = &actors["admin"];

    // Projects: the first one, by a slug of its own, and one that is archived, so that nobody has to say which.
    let called = ProjectPatch {
        name: Some(format!("{capital} project {word}{SECRET}")),
        slug: Some(format!("{word}-project")),
        archived: None,
    };
    let first = projects::update(app, bot, word, word, called).unwrap();
    put("project", &first.slug);
    put("project_id", &first.id);
    let old = NewProject {
        name: format!("{capital} old project {word}{SECRET}"),
        ..NewProject::default()
    };
    let old = projects::create(app, bot, word, old).unwrap();
    let away = ProjectPatch {
        archived: Some(true),
        ..ProjectPatch::default()
    };
    projects::update(app, bot, word, &old.id, away).unwrap();
    put("archived_project", &old.slug);

    // The board.
    let prefix = word.to_uppercase();
    boards::set_card_prefix(app, &person, word, &prefix).unwrap();
    put("prefix", &prefix);
    let first = boards::get(app, bot, word, None).unwrap();
    put("first_board", &first.id);
    let board = boards::create(app, bot, word, &format!("{capital} Board")).unwrap();
    put("board", &board.id);
    put("board_name", &board.name);
    let old = boards::create(app, bot, word, &format!("{capital} archived")).unwrap();
    boards::set_archived(app, bot, word, &old.id, true).unwrap();
    put("archived_board", &old.id);
    let new = NewColumn {
        name: format!("{capital} waiting"),
        kind: Kind::Todo,
        place: None,
    };
    let column = boards::create_column(app, bot, word, &board.id, new).unwrap();
    put("column", &column.id);
    put("column_name", &column.name);

    // Pages.
    let page = |slug: &str, more: NewPage| {
        let new = NewPage {
            title: format!("{capital} {slug} {word}{SECRET}"),
            body: format!(
                "# Heading\n\nshared {word}{SECRET} [[{word}-page]] [[home]] {prefix}-1\n\n## Second\n\nmore {word}{SECRET}\n"
            ),
            slug: Some(format!("{word}-{slug}")),
            labels: vec!["shared".into(), format!("{word}-label")],
            ..more
        };
        wiki::create(app, bot, word, new).unwrap()
    };
    let main = page("page", NewPage::default());
    put("page", &main.slug);
    put("page_id", &main.id);
    // One more version on the other side, so that it has a number that is nothing on this one.
    let versions = if word == "heron" { 2 } else { 4 };
    for version in 1..versions {
        let edit = Edit {
            base_version: version,
            summary: Some(format!("{word}{SECRET} summary")),
            append: Some(format!("{word}{SECRET} version")),
            ..Edit::default()
        };
        wiki::edit(app, bot, word, &main.id, edit).unwrap();
    }
    put("version", &versions.to_string());
    let under = NewPage {
        parent: Some(main.id.clone()),
        ..NewPage::default()
    };
    put("child", &page("child", under).slug);
    let loose = NewPage {
        place: Place::Loose,
        ..NewPage::default()
    };
    put("loose", &page("loose", loose.clone()).slug);
    page("report", loose);
    let renamed = page("before", NewPage::default());
    put("old_slug", &renamed.slug);
    wiki::rename(app, bot, word, &renamed.id, &format!("{word}-after")).unwrap();
    let old = page("archived", NewPage::default());
    put("archived_page", &old.slug);
    wiki::archive(app, bot, word, &old.id).unwrap();
    // Named the same on both.
    let home = NewPage {
        title: format!("Home {word}{SECRET}"),
        body: format!("shared {word}{SECRET}"),
        slug: Some("home".into()),
        ..NewPage::default()
    };
    wiki::create(app, bot, word, home).unwrap();
    put("home", "home");
    // Both found by the same words.
    for (n, body) in ["amber amber amber basil", "amber basil basil basil"]
        .into_iter()
        .enumerate()
    {
        let new = NewPage {
            title: format!("{capital} herbs {n}"),
            body: body.into(),
            ..NewPage::default()
        };
        wiki::create(app, bot, word, new).unwrap();
    }
    put("words", "amber basil");

    // Cards, in the first board's first column unless something moves them.
    let card = |name: &str, more: NewCard| {
        let new = NewCard {
            title: format!("{capital} {name} {word}{SECRET}"),
            description: format!("shared {word}{SECRET} [[{word}-page]] {prefix}-1"),
            labels: vec!["shared".into(), format!("{word}-label")],
            ..more
        };
        cards::create(app, bot, word, new).unwrap()
    };
    let main = card(
        "main",
        NewCard {
            priority: Priority::High,
            ..NewCard::default()
        },
    );
    put("card", &main.key);
    put("card_id", &main.id);
    let assigned = NewCard {
        blocked_by: vec![main.id.clone()],
        ..NewCard::default()
    };
    put("blocked", &card("blocked", assigned).key);
    put("free", &card("free", NewCard::default()).key);
    let theirs = NewCard {
        assignee: Some(member.user_id.clone()),
        ..NewCard::default()
    };
    put("assigned", &card("assigned", theirs).key);
    let archived = card("archived", NewCard::default());
    put("archived_card", &archived.key);
    let patch = CardPatch {
        archived: Some(true),
        ..CardPatch::default()
    };
    cards::update(app, bot, word, &archived.id, patch).unwrap();
    let claim = |who: &str, name: &str| {
        let card = card(name, NewCard::default());
        let request = ClaimRequest {
            card: Some(card.id.clone()),
            ..ClaimRequest::default()
        };
        claims::claim(app, &actors[who], word, request).unwrap();
        card
    };
    put("held", &claim("admin", "held").key);
    let done = claim("member", "done");
    claims::complete(app, &actors["member"], word, &done.id).unwrap();
    put("done", &done.key);
    let lapsed = claim("member", "lapsed");
    put("lapsed", &lapsed.key);
    put("lapsed_id", &lapsed.id);
    for (n, actor) in [bot, &person, bot].into_iter().enumerate() {
        let body = format!("remark {n} shared {word}{SECRET} [[{word}-page]] {prefix}-2");
        let comment = comments::create(app, actor, word, &main.id, body).unwrap();
        let key = if n == 1 { "person_comment" } else { "comment" };
        ids.insert(key, comment.id);
    }
    pages::link(app, bot, word, &main.id, &format!("{word}-page")).unwrap();
    ids.insert("card_by_both", card("by both", NewCard::default()).key);

    // Canvases: one with frames and what is said on them, one that is archived, and a frame that is.
    let canvas = |name: &str| {
        let new = NewCanvas {
            name: format!("{capital} {name} {word}{SECRET}"),
            slug: Some(format!("{word}-{name}")),
            project: None,
        };
        canvas::create(app, bot, word, new).unwrap()
    };
    let surface = canvas("canvas");
    let old = canvas("old-canvas");
    let away = CanvasPatch {
        archived: Some(true),
        ..CanvasPatch::default()
    };
    canvas::update(app, bot, word, &old.id, away).unwrap();
    canvas("other-canvas");
    let shown = |n: i64| format!("<h1># Heading</h1><p>shared {word}{SECRET} {n}</p>");
    let frame = |title: &str| {
        let new = NewFrame {
            title: format!("{capital} {title} {word}{SECRET}"),
            body: shown(1),
            summary: Some(format!("{word}{SECRET} summary")),
            ..NewFrame::default()
        };
        frames::create(app, bot, word, &surface.id, new).unwrap()
    };
    let live = frame("frame");
    for version in 1..versions {
        let new = Publish {
            base_version: version,
            body: Some(shown(version + 1)),
            summary: Some(format!("{word}{SECRET} summary")),
            replace: None,
        };
        versions::publish(app, bot, word, &live.id, new).unwrap();
    }
    frame("another");
    let gone = frame("archived");
    let away = FramePatch {
        archived: Some(true),
        ..FramePatch::default()
    };
    frames::update(app, bot, word, &gone.id, away).unwrap();
    let say = |actor: &Actor, reply_to: Option<&String>| {
        let new = NewComment {
            body: format!("point shared {word}{SECRET} [[{word}-page]] {prefix}-2"),
            reply_to: reply_to.cloned(),
            ..NewComment::default()
        };
        frame_comments::create(app, actor, word, &live.id, new).unwrap()
    };
    let point = say(bot, None).comment.id;
    let reply = say(&person, Some(&point)).replies.remove(0).id;
    say(&person, None);
    card_frames::link(app, bot, word, &main.id, &live.id).unwrap();
    for (key, value) in [
        ("canvas", surface.slug),
        ("canvas_id", surface.id.clone()),
        ("archived_canvas", old.slug),
        ("frame", live.id.clone()),
        ("archived_frame", gone.id),
        ("frame_comment", point),
        ("frame_reply", reply),
    ] {
        ids.insert(key, value);
    }

    // Files, on a card and on a page, and one that is no longer there.
    let attach = |owner: Owner, name: &str, bytes: Vec<u8>| {
        let upload = Upload::new(&format!("{word}-{name}"), bytes).unwrap();
        attachments::attach(app, bot, word, &owner, &upload).unwrap()
    };
    let on_card = || Owner::Card(main.id.clone());
    let text = format!("a shared file of {word}\n");
    let file = attach(on_card(), "file.txt", text.clone().into());
    let shot = attach(on_card(), "shot.png", image(word, 330));
    let on_page = Owner::Page(format!("{word}-page"));
    let page_file = attach(on_page, "notes.txt", format!("notes {word}{SECRET}").into());
    let gone = attach(on_card(), "gone.txt", format!("gone {word}{SECRET}").into());
    attachments::remove(app, bot, word, &gone.file.id).unwrap();
    let shows = format!("shared {word}{SECRET} ![shot](attachment:{})", shot.file.id);
    comments::create(app, bot, word, &main.id, shows).unwrap();
    ids.insert("file_text", text);
    ids.insert("etag", format!("\"{}\"", file.sha256));
    ids.insert("thumbnail_etag", format!("\"{}\"", shot.file.id));
    ids.insert("file", file.file.id);
    ids.insert("image", shot.file.id);
    ids.insert("page_file", page_file.file.id);

    // Reports, which nobody on the side hears of.
    let report = NewReport {
        what: What::Card,
        id: Some(main.key.clone()),
        reason: format!("spam {word}{SECRET}"),
    };
    let report = reports::create(app, &person, word, report).unwrap();
    ids.insert("report", report.reference);
    for (key, what) in [
        ("card_reported", format!("card:{}", ids["card"])),
        ("comment_reported", format!("comment:{}", ids["comment"])),
        ("page_reported", format!("page:{}", ids["page"])),
        ("file_reported", format!("file:{}", ids["file"])),
    ] {
        ids.insert(key, what);
    }
    ids.insert("both", "both".into());
    ids.insert("password", PASSWORD.into());
    ids.insert("label", format!("{word}-label"));
    let event = events::latest_id(app, bot, word).unwrap();
    ids.insert("event", event.to_string());
    side.ids = ids;
}

/// A workspace with nothing in it, and its one member, alone or beside a full one.
pub fn empty(beside: bool) -> (Copy, Caller) {
    let dir = tempfile::tempdir().unwrap();
    let app = open(dir.path());
    let new = users::NewUser {
        username: "ana".into(),
        display_name: None,
        password: PASSWORD.into(),
        is_admin: true,
    };
    let ana = Actor::user(users::create(&app, &Actor::System, new).unwrap().id);
    let secret = auth::log_in(&app, "ana", PASSWORD, "test").unwrap();
    let english = Language::English;
    workspaces::create(&app, &ana, "heron", "Heron Workspace", english).unwrap();
    if beside {
        let new = users::NewUser {
            username: "zebra-admin".into(),
            display_name: None,
            password: PASSWORD.into(),
            is_admin: true,
        };
        let admin = Actor::user(users::create(&app, &Actor::System, new).unwrap().id);
        workspaces::create(&app, &admin, "zebra", "Zebra Workspace", english).unwrap();
        members_and_all(&app, admin);
    }
    let copy = Copy::of(dir.path(), &Arc::default(), |_| {});
    (copy, Caller::session("ana", &secret))
}

fn members_and_all(app: &App, admin: Actor) {
    let new = users::NewUser {
        username: "zebra-viewer".into(),
        display_name: None,
        password: PASSWORD.into(),
        is_admin: false,
    };
    users::create(app, &Actor::System, new).unwrap();
    members::set(app, &admin, "zebra", "zebra-viewer", Role::Viewer).unwrap();
    let mut side = Side {
        word: "zebra",
        absent: "zorse",
        ids: BTreeMap::new(),
        agents: BTreeMap::new(),
        people: BTreeMap::new(),
        cursors: Vec::new(),
        marks: BTreeSet::new(),
        admin,
    };
    seed(app, &mut side);
}

/// Changes every count, position and latest thing of a side.
fn more(app: &App, side: &Side) {
    let (admin, ws) = (&side.admin, side.word);
    let (bot, _) = agent(app, side, "busy", Role::Admin);
    let bot = &Actor::agent(bot);
    let prefix = ws.to_uppercase();
    for n in 0..3 {
        let name = format!("{ws} more {n}");
        boards::create(app, bot, ws, &name).unwrap();
        let card = NewCard {
            title: name.clone(),
            description: format!("shared amber {ws}{SECRET} [[home]] [[heron-page]] {prefix}-1"),
            labels: vec!["shared".into()],
            priority: Priority::Urgent,
            ..NewCard::default()
        };
        let card = cards::create(app, bot, ws, card).unwrap();
        comments::create(app, admin, ws, &card.id, "shared".into()).unwrap();
        let page = NewPage {
            title: name,
            body: "shared [[home]] [[heron-page]]".into(),
            labels: vec!["shared".into()],
            place: if n == 0 { Place::Loose } else { Place::Wiki },
            ..NewPage::default()
        };
        wiki::create(app, bot, ws, page).unwrap();
    }
    claims::claim(app, bot, ws, ClaimRequest::default()).unwrap();
    let new = NewCanvas {
        name: format!("{ws} more"),
        ..NewCanvas::default()
    };
    let more = canvas::create(app, bot, ws, new).unwrap();
    for on in [&more.slug, side.id("canvas")] {
        let new = NewFrame {
            title: format!("{ws} more"),
            body: "<p>shared amber</p>".into(),
            card: Some(side.id("card").into()),
            ..NewFrame::default()
        };
        frames::create(app, bot, ws, on, new).unwrap();
    }
    let new = NewComment {
        body: format!("shared {prefix}-1"),
        ..NewComment::default()
    };
    frame_comments::create(app, admin, ws, side.id("frame"), new).unwrap();
    let upload = Upload::new(&format!("{ws}-more.txt"), b"a shared file".to_vec()).unwrap();
    let owner = Owner::Card(side.id("card").into());
    attachments::attach(app, bot, ws, &owner, &upload).unwrap();
    let report = NewReport {
        what: What::Workspace,
        id: None,
        reason: "spam".into(),
    };
    reports::create(app, bot, ws, report).unwrap();
}

/// The databases in a directory, however many there are.
fn databases(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(databases(&path));
        } else if path.extension().is_some_and(|kind| kind == "db") {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// Runs a statement on every database with the table.
fn update(dir: &Path, table: &str, sql: &str) {
    for path in databases(dir) {
        let connection = rusqlite::Connection::open(path).unwrap();
        if connection.table_exists(None, table).unwrap() {
            connection.execute(sql, []).unwrap();
        }
    }
}

/// A connection to each database, and its count of what others committed there.
type Watched = Vec<(rusqlite::Connection, i64)>;

fn watch(dir: &Path) -> Watched {
    let databases = databases(dir).into_iter();
    let open = databases.map(|path| rusqlite::Connection::open(path).unwrap());
    let count = |connection| {
        let count = commits(&connection);
        (connection, count)
    };
    open.map(count).collect()
}

fn commits(connection: &rusqlite::Connection) -> i64 {
    connection
        .pragma_query_value(None, "data_version", |row| row.get(0))
        .unwrap()
}

/// Where the bytes of files are, beside the database.
const STORE: &str = "files";

/// Each object of the store, as a row: whose it is, by its name, and what it has.
fn stored(dir: &Path) -> Vec<(String, String)> {
    fn walk(dir: &Path, into: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, into);
            } else {
                into.push(path);
            }
        }
    }
    let mut paths = Vec::new();
    walk(&dir.join(STORE), &mut paths);
    let row = |path: std::path::PathBuf| {
        let bytes = std::fs::read(&path).unwrap();
        let name = path.strip_prefix(dir).unwrap().display();
        let start = String::from_utf8_lossy(&bytes[..bytes.len().min(100)]).into_owned();
        (STORE.into(), format!("{name}: | {} {start}", bytes.len()))
    };
    paths.into_iter().map(row).collect()
}

/// Every row of every table, as text: the file, the table and the values. And every stored file.
#[derive(Default, PartialEq)]
pub struct Rows(pub BTreeSet<(String, String)>);

impl Rows {
    pub fn read(dir: &Path) -> Self {
        let mut rows: BTreeSet<_> = stored(dir).into_iter().collect();
        for path in databases(dir) {
            let file = path.strip_prefix(dir).unwrap().display().to_string();
            let connection = rusqlite::Connection::open(&path).unwrap();
            // One transaction, for one moment.
            connection.execute_batch("BEGIN").unwrap();
            // The search index is told by search_entries, which it is made from.
            let mut tables = connection
                .prepare(
                    "SELECT name FROM sqlite_schema t WHERE type = 'table'
                       AND name NOT LIKE 'sqlite_%' AND sql NOT LIKE 'CREATE VIRTUAL%'
                       AND NOT EXISTS (SELECT 1 FROM sqlite_schema v WHERE v.sql LIKE 'CREATE VIRTUAL%'
                                       AND t.name GLOB v.name || '_*')",
                )
                .unwrap();
            let tables = tables.query_map([], |row| row.get::<_, String>(0)).unwrap();
            for table in tables.map(Result::unwrap) {
                let mut all = connection
                    .prepare(&format!("SELECT * FROM {table}"))
                    .unwrap();
                let columns = all.column_count();
                let mut found = all.query([]).unwrap();
                while let Some(row) = found.next().unwrap() {
                    let mut text = format!("{table}:");
                    for column in 0..columns {
                        text.push_str(" | ");
                        match row.get_ref(column).unwrap() {
                            ValueRef::Null => text.push_str("null"),
                            ValueRef::Integer(value) => text.push_str(&value.to_string()),
                            ValueRef::Real(value) => text.push_str(&value.to_string()),
                            ValueRef::Text(value) => text.push_str(&String::from_utf8_lossy(value)),
                            ValueRef::Blob(value) => {
                                text.extend(value.iter().map(|byte| format!("{byte:02x}")));
                            }
                        }
                    }
                    rows.insert((file.clone(), text));
                }
            }
        }
        Self(rows)
    }

    pub fn without(&self, other: &Self) -> Self {
        Self(self.0.difference(&other.0).cloned().collect())
    }

    /// The ids in them, and the beginnings of tokens.
    fn marks(&self) -> BTreeSet<String> {
        let runs = self.0.iter().flat_map(|(_, text)| {
            text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
        });
        runs.filter(|run| is_id(run) || (run.starts_with("fdm_") && run.len() == 10))
            .map(str::to_owned)
            .collect()
    }
}

/// Whether it looks like a UUID.
pub fn is_id(run: &str) -> bool {
    let dash = |(at, c): (usize, char)| match at {
        8 | 13 | 18 | 23 => c == '-',
        _ => c.is_ascii_hexdigit(),
    };
    run.len() == 36 && run.chars().enumerate().all(dash)
}

/// A copy of both sides, to be changed.
pub struct Copy {
    pub app: App,
    pub router: Router,
    /// As they were when last looked at.
    rows: Arc<Rows>,
    watched: Watched,
    pub dir: TempDir,
    /// Where it is served, once a command has asked.
    pub url: tokio::sync::OnceCell<String>,
}

impl Copy {
    fn of(from: &Path, rows: &Arc<Rows>, change: impl FnOnce(&mut Config)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        copy_files(from, dir.path());
        let mut config = Config::new(dir.path().join(DATABASE));
        change(&mut config);
        let app = App::open(config).unwrap();
        Self {
            router: http::router(app.clone()),
            app,
            rows: rows.clone(),
            watched: watch(dir.path()),
            dir,
            url: tokio::sync::OnceCell::new(),
        }
    }

    /// What changed since the last time, as the rows that went and the rows that came. None if
    /// nothing was written at all.
    pub fn changes(&mut self) -> Option<(Rows, Rows)> {
        let still = |(connection, before): &(_, _)| commits(connection) == *before;
        let same = databases(self.dir.path()).len() == self.watched.len();
        let files = |rows: &Rows| -> Vec<(String, String)> {
            let files = rows.0.iter().filter(|(file, _)| file == STORE);
            files.cloned().collect()
        };
        let stored: BTreeSet<_> = stored(self.dir.path()).into_iter().collect();
        let same = same && stored.into_iter().eq(files(&self.rows));
        if same && self.watched.iter().all(still) {
            return None;
        }
        self.watched = watch(self.dir.path());
        let now = Rows::read(self.dir.path());
        let changes = (self.rows.without(&now), now.without(&self.rows));
        self.rows = Arc::new(now);
        Some(changes)
    }
}
