use std::net::SocketAddr;
use std::time::Duration;

use anyhow::Context;
use clap::builder::BoolishValueParser;
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::EnvFilter;

use crate::service::attachments::cleaning;
use crate::service::board::claims;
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
    /// The most that one attached file can have, in MB
    #[arg(long, env = "FEEDME_MAX_FILE_MB", value_name = "MB", default_value_t = 10,
          value_parser = clap::value_parser!(u64).range(1..=100))]
    max_file_mb: u64,
    /// The most that all the files of a workspace can have together, in MB. 0 takes no files
    ///
    /// Files removed lately count apart, up to as much again
    #[arg(long, env = "FEEDME_MAX_FILES_TOTAL_MB", value_name = "MB", default_value_t = 1024,
          value_parser = clap::value_parser!(u64).range(0..=1024 * 1024))]
    max_files_total_mb: u64,
    /// How many days the bytes of a removed file are kept, so that a database restored from a backup
    /// still finds it
    #[arg(long, env = "FEEDME_KEEP_REMOVED_FILES_DAYS", value_name = "DAYS", default_value_t = 30,
          value_parser = clap::value_parser!(u32).range(0..=3650))]
    keep_removed_files_days: u32,
    #[command(flatten)]
    storage: super::storage::Storage,
}

pub fn run(args: Args) -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let database = args.database.prepared()?;
    let app = App::open(Config {
        secure_cookies: args.secure_cookies,
        trust_proxy: args.trust_proxy,
        storage: args.storage.config(args.storage.storage, &database)?,
        keep_removed_days: args.keep_removed_files_days,
        max_file: args.max_file_mb * 1024 * 1024,
        max_files_total: args.max_files_total_mb * 1024 * 1024,
        ..Config::new(database)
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
    tokio::spawn(clean_files(app.clone()));
    let mut terminate = signal(SignalKind::terminate())?;
    let service = http::router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            tracing::info!("shutting down");
            app.shut_down();
        })
        .await?;
    Ok(())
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

/// Deletes the bytes of files that were removed long enough ago, and once a day looks for some that
/// nothing refers to.
async fn clean_files(app: App) {
    const MINUTES: u64 = 10;
    let mut interval = tokio::time::interval(Duration::from_secs(MINUTES * 60));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut turn = 0u64;
    loop {
        interval.tick().await;
        if let Err(error) = app.call(|app| cleaning::delete_due(app, false)).await {
            tracing::warn!("cannot delete removed files yet: {error}");
        }
        if turn.is_multiple_of(24 * 60 / MINUTES)
            && let Err(error) = app.call(cleaning::find_orphans).await
        {
            tracing::warn!("cannot look for files that nothing refers to: {error}");
        }
        turn += 1;
    }
}
