//! What the HTTP surfaces share: the router that joins them, and the event stream.

mod unread;

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Extensions, HeaderMap, HeaderName, HeaderValue, Uri, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::Stream;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::MissedTickBehavior;
use tower_http::trace::TraceLayer;
use tracing::Span;

use crate::operation::{AGAIN_HEADER, Operation, Surface};
use crate::service::overview::{Call, Client, Found, Outcome};
use crate::service::upkeep::{self, Health};
use crate::service::{auth, auth::Credential, events, workspaces};
use crate::{App, Error, Reason, Result, api, mcp, operation, web};

pub fn router(app: App) -> Router {
    Router::new()
        .nest("/api/v1", api::router())
        .merge(mcp::router())
        .merge(web::router())
        .route("/healthz", get(healthz))
        .layer(middleware::from_fn_with_state(
            app.clone(),
            security_headers,
        ))
        .layer(middleware::from_fn(operation::name_request))
        .layer(middleware::from_fn_with_state(app.clone(), count))
        .layer(TraceLayer::new_for_http().make_span_with(span))
        // Around everything that can refuse a request.
        .layer(middleware::map_request(unread::drain_unread))
        .with_state(app)
}

/// Counts what programs ask for, once it was answered (`service::overview`): the command that it is part of, or
/// the route. `mcp` counts its tools, whose answers say more than a status.
async fn count(State(app): State<App>, mut request: Request, next: Next) -> Response {
    let agent = request.headers().get(header::USER_AGENT);
    let agent = agent.and_then(|agent| agent.to_str().ok());
    let client = agent.and_then(Client::command_line);
    let again = request.headers().contains_key(AGAIN_HEADER);
    let found = Found::default();
    request.extensions_mut().insert(found.clone());
    let begun = Instant::now();
    let response = next.run(request).await;
    let took = begun.elapsed();

    let Some(operation) = response.extensions().get::<Operation>().copied() else {
        return response;
    };
    let counted = match operation.surface {
        Surface::Cli => true,
        Surface::Api => {
            !operation.name.ends_with(" /healthz") && !operation.name.ends_with(" /mcp")
        }
        Surface::Mcp | Surface::Web | Surface::Job => false,
    };
    // What the framework refuses by itself says no reason.
    let unnamed = Reason {
        code: "bad_request",
        about: "",
    };
    let reason = response.extensions().get::<Reason>().copied();
    let outcome = Outcome::by_status(response.status().as_u16(), reason.unwrap_or(unnamed));
    // A command counts once, however many requests it takes, and again if a later one goes wrong.
    let more = again && operation.surface == Surface::Cli && outcome == Outcome::Done;
    if counted && !more {
        app.counting().call(Call {
            operation,
            asker: found.get(),
            client: client.as_ref(),
            outcome,
            took,
            bytes: 0,
        });
    }
    response
}

/// What the log of a request starts with, when it is on. An upload address is as good as a token, so only
/// that it was one is said.
fn span(request: &Request) -> Span {
    let path = logged(request.uri().path());
    tracing::debug_span!("request", method = %request.method(), path)
}

fn logged(path: &str) -> &str {
    if path.starts_with("/upload/") {
        "/upload/…"
    } else {
        path
    }
}

/// 200 once `platform.db` answers and the workspaces open with this version (`upkeep::start`). One that does not, among
/// others that do, is that workspace's trouble and does not show here.
async fn healthz(State(app): State<App>) -> Response {
    let check =
        app.call(|app| app.platform_read(|db| Ok(db.query_row("SELECT 1", [], |_| Ok(()))?)));
    let what = match (check.await, upkeep::health(&app)) {
        (Err(_), _) => "database",
        (Ok(()), Health::Starting) => "starting",
        (Ok(()), Health::Bad) => "workspaces",
        (Ok(()), Health::Good | Health::Unknown) => return "ok".into_response(),
    };
    (axum::http::StatusCode::SERVICE_UNAVAILABLE, what).into_response()
}

/// No inline script or style anywhere, and no third-party request: content written by agents is
/// shown to people, and must not be able to run or to phone home. The isolating headers (own
/// origin, no features) hold for every surface, so one tenant's content cannot reach another's.
async fn security_headers(State(app): State<App>, request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in [
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; \
             connect-src 'self'; frame-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "same-origin"),
        // Keep each page to its own browsing-context group, and let nothing on it reach across
        // origins: belt and braces beside the CSP, for content any tenant's agents may have written.
        (
            HeaderName::from_static("cross-origin-opener-policy"),
            "same-origin",
        ),
        (
            HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
        // The app asks for no device feature but the full screen, for its images; say so, so an
        // embedded page cannot either.
        (
            HeaderName::from_static("permissions-policy"),
            "accelerometer=(), autoplay=(), camera=(), display-capture=(), encrypted-media=(), \
             fullscreen=(self), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), \
             midi=(), payment=(), usb=()",
        ),
        // An instance is its owner's, not a public site. Not in a robots.txt: one that kept crawlers
        // out would keep them from reading this, and they list addresses they have only seen linked.
        (HeaderName::from_static("x-robots-tag"), "noindex"),
    ] {
        headers
            .entry(name)
            .or_insert(HeaderValue::from_static(value));
    }
    // Over https, tell the browser to come back only over https. Gated on the same setting as the
    // Secure cookies, so a self-host over plain http is not told something it cannot keep. This host
    // only, not subdomains: a self-host may share its domain with other sites that are not over https.
    if app.config().secure_cookies {
        headers
            .entry(header::STRICT_TRANSPORT_SECURITY)
            .or_insert(HeaderValue::from_static("max-age=63072000"));
    }
    // Pages and answers are private to who asked. Assets set their own caching.
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    response
}

/// The address a request came from, for throttling.
pub fn client_address(app: &App, headers: &HeaderMap, extensions: &Extensions) -> String {
    let forwarded = headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.rsplit(',').next());
    match (app.config().trust_proxy, forwarded) {
        (true, Some(address)) => address.trim().to_owned(),
        _ => extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map_or_else(|| "unknown".into(), |info| info.0.ip().to_string()),
    }
}

/// Whether a host, as in a URL, is the machine itself: plain http to it is read by nobody else.
pub fn is_loopback(host: &str) -> bool {
    let address = host.trim_matches(['[', ']']).parse::<IpAddr>();
    host.eq_ignore_ascii_case("localhost") || address.is_ok_and(|address| address.is_loopback())
}

/// The address that this request reached the instance at, for commands that people copy into a shell.
/// None if it is not one that is safe there: it is what the browser said.
pub fn own_address(app: &App, headers: &HeaderMap, uri: &Uri) -> Option<String> {
    let host = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok());
    let host = host.or_else(|| uri.authority().map(|authority| authority.as_str()))?;
    let plain = |b: u8| b.is_ascii_alphanumeric() || b".-:[]".contains(&b);
    if host.is_empty() || host.starts_with('-') || !host.bytes().all(plain) {
        return None;
    }
    let forwarded = headers.get("x-forwarded-proto");
    let https = app.config().secure_cookies
        || (app.config().trust_proxy && forwarded.is_some_and(|scheme| scheme == "https"));
    Some(format!("{}://{host}", if https { "https" } else { "http" }))
}

/// Between two keep-alives. `assets/live.js` counts on it. Each also re-checks the credential, and looks
/// whether another process (the admin commands) wrote to the workspace's file, which is not opened for that.
const HEARTBEAT: Duration = Duration::from_secs(15);
/// Until a stream looks again in a workspace that is busy or does not open now.
const AGAIN: Duration = Duration::from_secs(2);
const BATCH: usize = 200;

/// What a stream says every `HEARTBEAT` when there is nothing to say.
#[derive(Clone, Copy)]
pub enum KeepAlive {
    /// A comment, which clients of the API skip: some take every `data:` for an event of the workspace.
    Comment,
    /// An event named `ping`. A browser tells the page nothing of a comment, and the page has to know that the
    /// connection lives. Pages of 2.0.3 and before do not listen for the name.
    Event,
}

impl KeepAlive {
    fn event(self) -> Event {
        match self {
            Self::Comment => Event::default().comment("ping"),
            Self::Event => Event::default().event("ping").data("ping"),
        }
    }
}

/// The workspace's events as they happen, each with its id. Starts after `Last-Event-ID`, else
/// after `since`, else now. Ends as soon as the credential or the access is gone.
pub async fn event_stream(
    app: App,
    credential: Credential,
    slug: String,
    headers: &HeaderMap,
    since: Option<i64>,
    alive: KeepAlive,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>> + use<>>> {
    let resume = match headers.get("last-event-id") {
        None => since,
        Some(value) => Some(
            value
                .to_str()
                .ok()
                .and_then(|value| value.parse().ok())
                .ok_or_else(|| Error::BadRequest("invalid Last-Event-ID".into()))?,
        ),
    };
    let mut shutdown = app.shutdown_signal();
    let (mut changes, mut last, who, actor) = {
        let (credential, slug) = (credential.clone(), slug.clone());
        app.call(move |app| {
            let actor = auth::authenticate(app, &credential)?;
            let access = workspaces::get(app, &actor, &slug)?;
            // Listen before reading: whatever commits in between is announced to us.
            let changes = app.changes(&access.workspace.id);
            let last = match resume {
                Some(id) => id,
                None => events::latest_id(app, &actor, &slug)?,
            };
            // Who it is, not the secret: an agent's tokens and a person's sessions share one place.
            let who = format!("{}:{}", actor.kind(), actor.id().unwrap_or_default());
            Ok((changes, last, who, actor))
        })
        .await?
    };
    // One identity may hold only so many streams at once. The place is given back when the stream is
    // dropped, so a client that closes and reopens does not pile them up.
    let _stream = app
        .open_stream(&who)
        .inspect_err(|_| app.usage().reached_a_limit(&actor))?;

    // The stream is read once the request that opened it has been answered.
    let operation = operation::current();
    Ok(Sse::new(async_stream::stream! {
        // Kept here so the identity's place is held until the stream itself ends.
        let _stream = _stream;
        let mut seen = None;
        let mut heartbeat = tokio::time::interval(HEARTBEAT);
        heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
        // The first tick is immediate, and sends the client its headers. It waits for what there is to say already, unless
        // that cannot be read now.
        let mut looked = false;
        while !*shutdown.borrow() {
            loop {
                let (credential, slug) = (credential.clone(), slug.clone());
                let mut look = seen.take();
                let batch = app.call(move |app| {
                    let actor = auth::authenticate(app, &credential)?;
                    let batch = events::news(app, &actor, &slug, last, BATCH, &mut look)?;
                    Ok((batch, look))
                });
                let batch = async {
                    match operation::scope(operation, batch).await {
                        // Whoever listens keeps their place meanwhile.
                        Err(Error::WorkspaceBusy | Error::WorkspaceUnavailable(_)) => {
                            tokio::time::sleep(AGAIN).await;
                            None
                        }
                        batch => Some(batch),
                    }
                };
                tokio::pin!(batch);
                // However long it takes, whoever listens hears that the connection lives.
                let batch = loop {
                    tokio::select! {
                        batch = &mut batch => break batch,
                        _ = heartbeat.tick(), if looked => {}
                    }
                    yield Ok(alive.event());
                };
                let batch = match batch {
                    Some(Ok((batch, look))) => {
                        seen = look;
                        batch
                    }
                    None if *shutdown.borrow() => return,
                    None => {
                        looked = true;
                        continue;
                    }
                    Some(Err(error)) => {
                        tracing::debug!(%error, "event stream closed");
                        return;
                    }
                };
                let more = batch.len() == BATCH;
                for event in batch {
                    last = event.id;
                    let json = serde_json::to_string(&event).expect("an event serializes");
                    yield Ok(Event::default().id(event.id.to_string()).data(json));
                }
                if !more {
                    break;
                }
            }
            looked = true;
            let beat = tokio::select! {
                _ = heartbeat.tick() => true,
                _ = shutdown.changed() => false,
                change = changes.recv() => match change {
                    Ok(()) | Err(RecvError::Lagged(_)) => false,
                    Err(RecvError::Closed) => return,
                },
            };
            if beat {
                yield Ok(alive.event());
            }
        }
    }))
}

/// `text` as one segment of an address, or as a value in its query: everything but what RFC 3986 leaves
/// unreserved is encoded. An address in a header, as of a redirect, can only have ASCII.
pub fn segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte.into());
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::logged;

    #[test]
    fn an_upload_address_is_not_logged() {
        assert_eq!(logged("/upload/secret/a.png"), "/upload/…");
        assert_eq!(logged("/w/casa/board"), "/w/casa/board");
    }
}
