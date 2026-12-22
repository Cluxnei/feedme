//! Which server to talk to, and as whom: from the environment, or the file `feedme login` writes.

use std::fs;
use std::io::{BufRead, IsTerminal, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::Connection;
use super::failure::{AUTH, Failure, OTHER, Result};
use super::http::{Client, Server};
use super::output::{Output, text};

#[derive(Serialize, Deserialize)]
struct Saved {
    url: String,
    token: String,
    /// `--allow-http` was given with the login.
    #[serde(default)]
    allow_http: bool,
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn path() -> Result<PathBuf> {
    if let Some(path) = variable("FEEDME_CONFIG") {
        return Ok(path.into());
    }
    let base = match (variable("XDG_CONFIG_HOME"), variable("HOME")) {
        (Some(config), _) => PathBuf::from(config),
        (None, Some(home)) => PathBuf::from(home).join(".config"),
        (None, None) => {
            return Err(Failure::usage(
                "there is no home directory to keep a config file in: set FEEDME_CONFIG",
            ));
        }
    };
    Ok(base.join("feedme/config.json"))
}

fn load() -> Result<Option<Saved>> {
    let Ok(path) = path() else { return Ok(None) };
    let broken = |error: String| {
        let message = format!("cannot read {}: {error}", path.display());
        Failure::new(OTHER, "config", message)
    };
    match fs::read_to_string(&path) {
        Ok(json) => serde_json::from_str(&json)
            .map(Some)
            // Without serde's message, which may quote the file.
            .map_err(|_| broken("it is not what `feedme login` writes; log in again".into())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(broken(error.to_string())),
    }
}

/// The environment wins over the file, each on its own. But a token from the file only ever goes
/// to the server it was saved for.
pub fn server(options: &Connection) -> Result<(Server, String)> {
    let url = options.url.clone().filter(|url| !url.is_empty());
    let token = variable("FEEDME_TOKEN");
    let saved = match (&url, &token) {
        (Some(_), Some(_)) => None,
        _ => load()?,
    };
    let allow = options.allow_http || saved.as_ref().is_some_and(|saved| saved.allow_http);
    let url = url
        .or_else(|| saved.as_ref().map(|saved| saved.url.clone()))
        .ok_or_else(|| {
            Failure::usage("which server? Set FEEDME_URL and FEEDME_TOKEN, or run `feedme login`")
        })?;
    let elsewhere = saved.as_ref().is_some_and(|saved| !same(&saved.url, &url));
    // Permission to use plain http was for the saved server too.
    let server = Server::parse(&url, options.allow_http || (allow && !elsewhere))?;
    let token = match (token, saved) {
        (Some(token), _) => token,
        (None, Some(saved)) if !elsewhere => saved.token,
        (None, saved) => {
            let message = match saved {
                None => "no token: set FEEDME_TOKEN, or run `feedme login`".into(),
                Some(saved) => format!(
                    "the saved token is for {}, not {url}: set FEEDME_TOKEN, or log in there",
                    saved.url
                ),
            };
            return Err(Failure::new(AUTH, "no_token", message));
        }
    };
    Ok((server, token))
}

pub fn client(options: &Connection) -> Result<Client> {
    let (server, token) = server(options)?;
    Client::new(server, &token)
}

fn same(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// With a one-time code, or else with a token from stdin.
pub fn login(options: &Connection, code: Option<&str>, output: Output) -> Result<()> {
    let url = options.url.as_deref().filter(|url| !url.is_empty());
    let url = url.ok_or_else(|| Failure::usage("which server? Give --url or set FEEDME_URL"))?;
    let server = Server::parse(url, options.allow_http)?;
    let path = path()?;
    let keep = |token: String| {
        let saved = Saved {
            url: url.trim_end_matches('/').to_owned(),
            token,
            allow_http: options.allow_http,
        };
        save(&path, &saved).map_err(|error| {
            let message = format!("cannot write {}: {error}", path.display());
            Failure::new(OTHER, "config", message)
        })?;
        Ok(saved)
    };
    let me = |token: &str| Client::new(server.clone(), token)?.get(&["me"], &[]);
    let (saved, me) = match code {
        // The token is good, and the code is spent: keep it before anything else can fail.
        Some(code) => {
            let saved = keep(server.exchange(code)?)?;
            let me = me(&saved.token)?;
            (saved, me)
        }
        None => {
            let token = read_token()?;
            let me = me(&token)?;
            (keep(token)?, me)
        }
    };
    output.show(&me, |me| {
        format!(
            "logged in to {} as {} in {}, saved in {}",
            saved.url,
            text(me, "/agent/name"),
            text(me, "/workspace"),
            path.display()
        )
    });
    if variable("FEEDME_TOKEN").is_some() {
        output.note("FEEDME_TOKEN is set, and wins over what was saved");
    }
    Ok(())
}

/// Never an argument: those end up in the shell's history and the process list.
fn read_token() -> Result<String> {
    let unreadable = |error| Failure::usage(format!("cannot read the token: {error}"));
    let token = if std::io::stdin().is_terminal() {
        rpassword::prompt_password("Token: ").map_err(unreadable)?
    } else {
        let mut line = String::new();
        let mut stdin = std::io::stdin().lock();
        stdin.read_line(&mut line).map_err(unreadable)?;
        line
    };
    let token = token.trim();
    if token.is_empty() {
        return Err(Failure::usage("no token on stdin"));
    }
    Ok(token.to_owned())
}

/// Through a new file, so that the token is never in one that others can read, nor half written.
fn save(path: &std::path::Path, saved: &Saved) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700).create(parent)?;
    }
    let mut new = path.as_os_str().to_owned();
    new.push(format!(".{}.new", std::process::id()));
    let new = PathBuf::from(new);
    let write = || {
        let mut options = fs::OpenOptions::new();
        let mut file = options
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(&serde_json::to_vec_pretty(saved)?)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::rename(&new, path)
    };
    write().inspect_err(|_| drop(fs::remove_file(&new)))
}
