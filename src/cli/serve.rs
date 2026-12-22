use std::net::SocketAddr;
use std::time::Duration;

use anyhow::Context;
use clap::builder::BoolishValueParser;
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::EnvFilter;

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
    /// They are in the database, so each backup that is kept has them all again
    #[arg(long, env = "FEEDME_MAX_FILES_TOTAL_MB", value_name = "MB", default_value_t = 1024,
          value_parser = clap::value_parser!(u64).range(0..=1024 * 1024))]
    max_files_total_mb: u64,
}

pub fn run(args: Args) -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let app = App::open(Config {
        secure_cookies: args.secure_cookies,
        trust_proxy: args.trust_proxy,
        max_file: args.max_file_mb * 1024 * 1024,
        max_files_total: args.max_files_total_mb * 1024 * 1024,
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
