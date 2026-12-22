use std::net::SocketAddr;

use anyhow::Context;
use clap::builder::BoolishValueParser;
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::EnvFilter;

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
}

pub fn run(args: Args) -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let app = App::open(Config {
        secure_cookies: args.secure_cookies,
        trust_proxy: args.trust_proxy,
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
