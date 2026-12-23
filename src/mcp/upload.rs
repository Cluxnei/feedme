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
use axum::http::{Extensions, HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::put;

use super::text;
use crate::http::client_address;
use crate::service::attachments::Owner;
use crate::service::{auth, auth::Credential};
use crate::time::Timestamp;
use crate::{App, Error, Result, files};

pub const MINUTES: i64 = 10;
/// In a workspace at once. The oldest makes room for a new one, and none of another workspace does.
const MOST: usize = 100;

#[derive(Clone)]
pub struct Address {
    /// Checked again at each file: a token that is revoked takes its addresses along.
    pub credential: Credential,
    pub ws: String,
    pub owner: Owner,
}

/// By workspace, and then by the secret in each.
type Given = HashMap<String, HashMap<String, (Timestamp, Address)>>;

#[derive(Default)]
pub struct Addresses(Mutex<Given>);

impl Addresses {
    /// The path of a new address, which ends in `/` for curl to put the file's name after it.
    pub fn give(&self, address: Address) -> Result<String> {
        let secret = auth::new_secret()?;
        let now = Timestamp::now();
        let mut given = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        given.retain(|_, own| {
            own.retain(|_, (expires_at, _)| *expires_at > now);
            !own.is_empty()
        });
        let own = given.entry(address.ws.clone()).or_default();
        if own.len() >= MOST {
            let oldest = own.iter().min_by_key(|(_, (expires_at, _))| *expires_at);
            if let Some(oldest) = oldest.map(|(secret, _)| secret.clone()) {
                own.remove(&oldest);
            }
        }
        let path = format!("/upload/{secret}/");
        own.insert(secret, (now.plus_seconds(MINUTES * 60), address));
        Ok(path)
    }

    fn find(&self, secret: &str) -> Option<Address> {
        let given = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (expires_at, address) = given.values().find_map(|own| own.get(secret))?;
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
    extensions: Extensions,
    body: Body,
) -> Response {
    let attached = async {
        let client = client_address(&app, &headers, &extensions);
        let Some(address) = app.upload_addresses().find(&secret) else {
            // A guess at an address counts as one at a token does.
            let gone = Error::NotFound("upload address");
            return Err(auth::refuse(&app, &client, gone));
        };
        let credential = address.credential;
        let actor = app
            .call(move |app| auth::admit(app, &credential, &client))
            .await?
            .actor;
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
            let next = match &error {
                Error::NotFound("upload address") => {
                    ". It may have expired: attach_file gives another"
                }
                _ => "",
            };
            let mut response = (status, format!("error: {error}{next}\n")).into_response();
            if let Error::RateLimited { retry_after } = error {
                let headers = response.headers_mut();
                headers.insert(header::RETRY_AFTER, retry_after.into());
            }
            response
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspace_only_pushes_out_its_own_addresses() {
        let addresses = Addresses::default();
        let give = |ws: &str| {
            let path = addresses.give(Address {
                credential: Credential::Token("t".into()),
                ws: ws.into(),
                owner: Owner::Card("A-1".into()),
            });
            path.unwrap().split('/').nth(2).unwrap().to_owned()
        };
        let there = give("loja");
        let here: Vec<String> = (0..MOST + 5).map(|_| give("casa")).collect();
        let left = here
            .iter()
            .filter(|secret| addresses.find(secret).is_some());
        assert_eq!(left.count(), MOST);
        assert!(addresses.find(here.last().unwrap()).is_some());
        assert_eq!(addresses.find(&there).unwrap().ws, "loja");
    }
}
