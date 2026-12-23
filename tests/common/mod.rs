//! A database with two workspaces, `casa` and `loja`, and someone in each role.
#![allow(dead_code)] // Each test binary uses a part of it.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, Response, StatusCode, header};
use feedme::service::{Actor, Role, agents, members, tokens, users, workspaces};
use feedme::store::{S3, StorageConfig};
use feedme::{App, Config, Language, http};
use http_body_util::BodyExt;
use serde_json::Value;
use tempfile::TempDir;
use tower::ServiceExt;

pub const PASSWORD: &str = "correct horse battery";

pub struct World {
    pub app: App,
    pub dir: TempDir,
    /// Instance admin, and admin of both workspaces.
    pub root: Actor,
    /// Member of casa only, with `PASSWORD`.
    pub ana: Actor,
    /// Viewer of casa only.
    pub rui: Actor,
    /// In no workspace.
    pub outsider: Actor,
}

/// Of a database in this folder. Its files are beside it or, with FEEDME_TEST_S3_ENDPOINT, in the bucket
/// `feedme-test` of that service, under a prefix of their own: the same tests run on both.
pub fn config(dir: &TempDir) -> Config {
    let mut config = Config::new(dir.path().join("test.db"));
    if let Ok(endpoint) = std::env::var("FEEDME_TEST_S3_ENDPOINT") {
        let name = dir.path().file_name().unwrap().to_string_lossy();
        let of = |name: &str| std::env::var(name).expect(name);
        config.storage = StorageConfig::S3(S3 {
            endpoint,
            region: "us-east-1".into(),
            bucket: "feedme-test".into(),
            prefix: format!(
                "run-{}",
                name.replace(|c: char| !c.is_ascii_alphanumeric(), "")
            ),
            path_style: true,
            access_key: of("FEEDME_TEST_S3_KEY"),
            secret_key: of("FEEDME_TEST_S3_SECRET"),
            silence: S3::SILENCE,
        });
    }
    config
}

impl World {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let app = App::open(config(&dir)).unwrap();
        let user = |name: &str, is_admin| {
            let new = users::NewUser {
                username: name.into(),
                display_name: None,
                password: PASSWORD.into(),
                is_admin,
            };
            Actor::user(users::create(&app, &Actor::System, new).unwrap().id)
        };
        let root = user("root", true);
        let ana = user("ana", false);
        let rui = user("rui", false);
        let outsider = user("outsider", false);
        workspaces::create(&app, &root, "casa", "Casa", Language::Portuguese).unwrap();
        workspaces::create(&app, &root, "loja", "Loja", Language::Portuguese).unwrap();
        members::set(&app, &root, "casa", "ana", Role::Member).unwrap();
        members::set(&app, &root, "casa", "rui", Role::Viewer).unwrap();
        Self {
            app,
            dir,
            root,
            ana,
            rui,
            outsider,
        }
    }

    pub fn agent(&self, workspace: &str, name: &str, role: Role) -> TestAgent {
        let agent = agents::create(&self.app, &self.root, workspace, name, role).unwrap();
        let created = tokens::create(&self.app, &self.root, workspace, name, "test").unwrap();
        TestAgent {
            actor: Actor::agent(&agent.id),
            id: agent.id,
            token: created.secret,
            token_id: created.token.id,
        }
    }

    /// Another connection to `platform.db`, as another process would have.
    pub fn raw(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.dir.path().join("platform.db")).unwrap()
    }

    /// And to the file of a workspace.
    pub fn raw_of(&self, slug: &str) -> rusqlite::Connection {
        let sql = "SELECT id FROM workspaces WHERE slug = ?1";
        let id: String = self.raw().query_row(sql, [slug], |row| row.get(0)).unwrap();
        let file = self.dir.path().join(format!("workspaces/{id}.db"));
        rusqlite::Connection::open(file).unwrap()
    }

    /// Runs a statement on every database that has the tables it is about, and returns how many rows it changed.
    pub fn execute(
        &self,
        sql: &str,
        params: impl rusqlite::Params + Clone,
    ) -> rusqlite::Result<usize> {
        let mut changed = 0;
        for database in having(self.dir.path(), sql) {
            changed += database.execute(sql, params.clone())?;
        }
        Ok(changed)
    }

    /// The sum of what a query answers on each database that has its tables.
    pub fn count(&self, sql: &str) -> i64 {
        let databases = having(self.dir.path(), sql).into_iter();
        let answers =
            databases.map(|db| db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap());
        answers.sum()
    }

    pub fn router(&self) -> Router {
        http::router(self.app.clone())
    }

    pub async fn send(&self, request: Request<Body>) -> Response<Body> {
        self.router().oneshot(request).await.unwrap()
    }

    /// Calls the API and returns the status and the JSON answer, Null if empty.
    pub async fn api(
        &self,
        token: &str,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/v1{path}"))
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or(Body::empty(), |body| Body::from(body.to_string())))
            .unwrap();
        let response = self.send(request).await;
        let status = response.status();
        let text = text(response).await;
        let json = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or_else(|_| panic!("not JSON: {text}"))
        };
        (status, json)
    }
}

/// `platform.db`, and the file of each workspace.
pub fn databases(folder: &Path) -> Vec<std::path::PathBuf> {
    let mut found = vec![folder.join("platform.db")];
    let files = std::fs::read_dir(folder.join("workspaces"));
    let files = files.into_iter().flatten().map(|file| file.unwrap().path());
    found.extend(files.filter(|file| file.extension().is_some_and(|kind| kind == "db")));
    found[1..].sort();
    found
}

/// All that is in them, as it is on the disk.
pub fn all_bytes(folder: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    for file in databases(folder) {
        let db = rusqlite::Connection::open(&file).unwrap();
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        bytes.extend(std::fs::read(&file).unwrap());
    }
    bytes
}

/// The databases on which a statement means something.
fn having(folder: &Path, sql: &str) -> Vec<rusqlite::Connection> {
    let all = databases(folder).into_iter();
    let open = all.map(|file| rusqlite::Connection::open(file).unwrap());
    let found: Vec<_> = open.filter(|db| db.prepare(sql).is_ok()).collect();
    assert!(
        !found.is_empty(),
        "no database has what this is about: {sql}"
    );
    found
}

pub struct TestAgent {
    pub actor: Actor,
    pub id: String,
    pub token: String,
    pub token_id: String,
}

pub async fn text(response: Response<Body>) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// `feedme serve`, the real binary, on this database.
pub fn server(database: &Path, address: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_feedme"));
    command
        .args(["serve", "--listen", address, "--db"])
        .arg(database)
        .env("RUST_LOG", "info")
        .env("NO_COLOR", "1")
        .stdout(Stdio::piped());
    command
}

/// It, once it listens, and where.
pub fn serve_file(database: &Path, address: &str) -> (Child, String) {
    let mut child = server(database, address).spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let address = lines.find_map(|line| {
        Some(
            line.unwrap()
                .split_once("listening on http://")?
                .1
                .trim()
                .to_owned(),
        )
    });
    let address = address.expect("where it listens");
    std::thread::spawn(move || lines.for_each(drop));
    (child, address)
}
