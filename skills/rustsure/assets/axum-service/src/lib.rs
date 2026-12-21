//! `main.rs` only reads settings and starts the server. Everything else is here,
//! so tests can call `app` without opening a port.

mod error;
mod tasks;

use std::time::Duration;

use axum::{Router, http::StatusCode, routing::get};
use sqlx::SqlitePool;
use tower_http::{limit::RequestBodyLimitLayer, timeout::TimeoutLayer, trace::TraceLayer};

pub use error::AppError;

/// Shared by all requests. Cloning it is cheap: the pool is a handle.
#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
}

impl AppState {
    /// Opens the database and brings its tables up to date.
    pub async fn connect(url: &str) -> Result<Self, sqlx::Error> {
        let db = SqlitePool::connect(url).await?;
        sqlx::migrate!().run(&db).await?;
        Ok(Self { db })
    }
}

pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .merge(tasks::routes())
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(10),
        ))
        .layer(RequestBodyLimitLayer::new(64 * 1024))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
