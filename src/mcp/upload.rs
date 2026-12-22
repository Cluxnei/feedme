//! Addresses to send files to. A file inside a tool call would pass through the model, a token for
//! every few bytes of it. So `attach_file` gives out an address instead, which a shell command can send
//! any file to: a secret one, that attaches to one card or page as the agent that asked, for a while.
//!
//! They are in memory: one that a restart takes away is asked for again, and none ends up in a backup.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::put;

use super::text;
use crate::service::attachments::Owner;
use crate::service::{auth, auth::Credential};
use crate::time::Timestamp;
use crate::{App, Error, Result, files};

pub const MINUTES: i64 = 10;
/// More than any agent needs at once; the oldest goes first.
const MOST: usize = 1000;

#[derive(Clone)]
pub struct Address {
    /// Checked again at each file: a token that is revoked takes its addresses along.
    pub credential: Credential,
    pub ws: String,
    pub owner: Owner,
}

#[derive(Default)]
pub struct Addresses(Mutex<HashMap<String, (Timestamp, Address)>>);

impl Addresses {
    /// The path of a new address, which ends in `/` for curl to put the file's name after it.
    pub fn give(&self, address: Address) -> Result<String> {
        let secret = auth::new_secret()?;
        let now = Timestamp::now();
        let mut given = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        given.retain(|_, (expires_at, _)| *expires_at > now);
        if given.len() >= MOST {
            let oldest = given.iter().min_by_key(|(_, (expires_at, _))| *expires_at);
            if let Some(oldest) = oldest.map(|(secret, _)| secret.clone()) {
                given.remove(&oldest);
            }
        }
        let path = format!("/upload/{secret}/");
        given.insert(secret, (now.plus_seconds(MINUTES * 60), address));
        Ok(path)
    }

    fn find(&self, secret: &str) -> Option<Address> {
        let given = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (expires_at, address) = given.get(secret)?;
        (*expires_at > Timestamp::now()).then(|| address.clone())
    }
}

pub fn router() -> Router<App> {
    Router::new().route("/upload/{secret}/{name}", put(receive).post(receive))
}

/// Answers in text, which the agent reads from its shell.
async fn receive(
    State(app): State<App>,
    Path((secret, name)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let attached = async {
        let gone = Error::NotFound("upload address");
        let address = app.upload_addresses().find(&secret).ok_or(gone)?;
        let credential = address.credential;
        let actor = app
            .call(move |app| auth::authenticate(app, &credential))
            .await?;
        files::receive(&app, actor, address.ws, address.owner, name, &headers, body).await
    };
    match attached.await {
        Ok(attached) => {
            (StatusCode::CREATED, text::attached(&attached.file) + "\n").into_response()
        }
        Err(error) => {
            if let Error::Internal(cause) = &error {
                tracing::error!("{cause:#}");
            }
            let status = StatusCode::from_u16(error.status()).expect("a valid status");
            let next = match error {
                Error::NotFound("upload address") => {
                    ". It may have expired: attach_file gives another"
                }
                _ => "",
            };
            (status, format!("error: {error}{next}\n")).into_response()
        }
    }
}
