use std::time::Duration;

use anyhow::Context;
use axum_service::{AppState, app};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

/// How long open requests may take after the signal to stop.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(15);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let database = env_or("DATABASE_URL", "sqlite://tasks.db?mode=rwc");
    let address = env_or("BIND", "127.0.0.1:3000");

    let state = AppState::connect(&database)
        .await
        .context("could not open the database")?;
    let listener = TcpListener::bind(&address)
        .await
        .with_context(|| format!("could not listen on {address}"))?;
    tracing::info!("listening on {address}");

    let server = axum::serve(listener, app(state)).with_graceful_shutdown(shutdown_signal());
    let limit = async {
        shutdown_signal().await;
        tokio::time::sleep(SHUTDOWN_LIMIT).await;
    };
    tokio::select! {
        result = server => result?,
        // One client that never finishes its request must not keep the program alive.
        () = limit => tracing::warn!("stopped before all requests were finished"),
    }
    Ok(())
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_owned())
}

/// Resolves on Ctrl+C, or on SIGTERM, which is what containers send.
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "cannot listen for ctrl+c");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(error) => {
                tracing::error!(%error, "cannot listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}
