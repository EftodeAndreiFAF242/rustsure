use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::{FromRequestParts, Path, State},
    http::{request::Parts, StatusCode},
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use tower_http::{limit::RequestBodyLimitLayer, timeout::TimeoutLayer};

#[derive(Clone, Default)]
pub struct AppState {
    notes: Arc<Mutex<HashMap<(String, u32), Note>>>,
    /// How long `/slow` takes.
    pub delay: Duration,
}

#[derive(Clone, Serialize, Deserialize)]
struct Note {
    text: String,
}

/// The user name from the `x-user` header.
struct User(String);

impl<S: Send + Sync> FromRequestParts<S> for User {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .headers
            .get("x-user")
            .and_then(|v| v.to_str().ok())
            .filter(|v| !v.is_empty())
            .map(|v| User(v.to_owned()))
            .ok_or(StatusCode::UNAUTHORIZED)
    }
}

pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/notes/{id}", get(read).put(write))
        .route("/files/{*path}", get(file))
        .route("/slow", get(slow))
        .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_millis(200)))
        .layer(RequestBodyLimitLayer::new(1024))
        .with_state(state)
}

async fn read(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<u32>,
) -> Result<Json<Note>, StatusCode> {
    let notes = state.notes.lock().unwrap();
    notes
        .get(&(user.0, id))
        .cloned()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

async fn write(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<u32>,
    Json(note): Json<Note>,
) -> StatusCode {
    state.notes.lock().unwrap().insert((user.0, id), note);
    StatusCode::NO_CONTENT
}

async fn file(Path(path): Path<String>) -> String {
    format!("file {path}")
}

async fn slow(State(state): State<AppState>) -> &'static str {
    tokio::time::sleep(state.delay).await;
    "done"
}
