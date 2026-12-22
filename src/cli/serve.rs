use std::net::SocketAddr;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::builder::BoolishValueParser;
use tracing_subscriber::EnvFilter;

use crate::os::Stops;
use crate::service::board::claims;
use crate::service::reports;
use crate::service::usage::{self, Limits};
use crate::{App, Config, http};

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    database: super::Database,
    /// The address to listen on
    #[arg(long, env = "FEEDME_LISTEN", default_value = "127.0.0.1:3000")]
    listen: SocketAddr,
    /// Mark cookies Secure. Set it whenever people reach feedme over https
    #[arg(long, env = "FEEDME_SECURE_COOKIES", value_parser = BoolishValueParser::new())]
    secure_cookies: bool,
    /// Take client addresses from X-Forwarded-For. Set it only behind a proxy that writes it
    #[arg(long, env = "FEEDME_TRUST_PROXY", value_parser = BoolishValueParser::new())]
    trust_proxy: bool,
    /// Where who is suspended can appeal: an email address, a link, or a few words. They are shown it
    #[arg(long, env = "FEEDME_CONTACT")]
    contact: Option<String>,
    #[command(flatten)]
    limits: LimitArgs,
}

/// How many requests and changes a minute are far too many. Twice as many can come at once. 0 is no limit.
#[derive(clap::Args)]
#[command(next_help_heading = "Limits, a minute (0 for none)")]
struct LimitArgs {
    /// Requests of one person or agent
    #[arg(long, env = "FEEDME_LIMIT_REQUESTS", value_name = "N", default_value_t = Limits::default().requests)]
    limit_requests: u32,
    /// Changes by one person or agent
    #[arg(long, env = "FEEDME_LIMIT_WRITES", value_name = "N", default_value_t = Limits::default().writes)]
    limit_writes: u32,
    /// Requests of all the agents of a workspace
    #[arg(long, env = "FEEDME_LIMIT_WORKSPACE_REQUESTS", value_name = "N", default_value_t = Limits::default().workspace_requests)]
    limit_workspace_requests: u32,
    /// Changes by everyone in a workspace
    #[arg(long, env = "FEEDME_LIMIT_WORKSPACE_WRITES", value_name = "N", default_value_t = Limits::default().workspace_writes)]
    limit_workspace_writes: u32,
    /// Requests of one address whose token or session is not accepted
    #[arg(long, env = "FEEDME_LIMIT_REFUSED", value_name = "N", default_value_t = Limits::default().refused)]
    limit_refused: u32,
}

pub fn run(args: Args) -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let app = App::open(Config {
        secure_cookies: args.secure_cookies,
        trust_proxy: args.trust_proxy,
        contact: args.contact.filter(|contact| !contact.trim().is_empty()),
        limits: Limits {
            requests: args.limits.limit_requests,
            writes: args.limits.limit_writes,
            workspace_requests: args.limits.limit_workspace_requests,
            workspace_writes: args.limits.limit_workspace_writes,
            refused: args.limits.limit_refused,
        },
        ..Config::new(args.database.prepared()?)
    })
    .map_err(super::explain)?;
    tokio::runtime::Runtime::new()?.block_on(serve(app, args.listen))
}

async fn serve(app: App, address: SocketAddr) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("cannot listen on {address}"))?;
    tracing::info!("listening on http://{}", listener.local_addr()?);
    tokio::spawn(log_expired_claims(app.clone()));
    tokio::spawn(keep_usage(app.clone()));
    let counted = app.clone();
    let mut stops = Stops::listen()?;
    let service = http::router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service)
        .with_graceful_shutdown(async move {
            stops.next().await;
            tracing::info!("shutting down");
            app.shut_down();
        })
        .await?;
    // What was counted in the last minute.
    if let Err(error) = counted.call(usage::flush).await {
        tracing::warn!("cannot keep the usage counts: {error}");
    }
    Ok(())
}

/// Writes the usage counts down every minute, and measures what grew every hour.
async fn keep_usage(app: App) {
    let mut interval = tokio::time::interval(Duration::from_secs(60));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut measured: Option<Instant> = None;
    loop {
        interval.tick().await;
        if let Err(error) = app.call(usage::flush).await {
            tracing::warn!("cannot keep the usage counts: {error}");
        }
        if measured.is_none_or(|at| at.elapsed() >= Duration::from_secs(60 * 60)) {
            measured = Some(Instant::now());
            if let Err(error) = app.call(usage::measure).await {
                tracing::warn!("cannot measure the workspaces: {error}");
            }
            if let Err(error) = app.call(reports::forget).await {
                tracing::warn!("cannot drop the copies of old reports: {error}");
            }
        }
    }
}

/// Tells open pages and streams when a claim runs out. See `claims::log_expired`.
async fn log_expired_claims(app: App) {
    let mut interval = tokio::time::interval(Duration::from_secs(5));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        if let Err(error) = app.call(claims::log_expired).await {
            tracing::warn!("cannot log expired claims: {error}");
        }
    }
}
