use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::get,
};
use serde::{Deserialize, Serialize};

use crate::{AppError, AppState};

const MAX_TITLE_CHARS: usize = 200;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tasks", get(list).post(create))
        .route("/tasks/{id}", get(read))
}

#[derive(Debug, Serialize, sqlx::FromRow)]
struct Task {
    id: i64,
    title: String,
    done: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NewTask {
    title: String,
}

impl NewTask {
    fn checked_title(&self) -> Result<&str, AppError> {
        let title = self.title.trim();
        if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
            return Err(AppError::Invalid(format!(
                "title must have 1 to {MAX_TITLE_CHARS} characters"
            )));
        }
        Ok(title)
    }
}

async fn create(
    State(state): State<AppState>,
    Json(new): Json<NewTask>,
) -> Result<(StatusCode, Json<Task>), AppError> {
    let task = sqlx::query_as("INSERT INTO tasks (title) VALUES (?) RETURNING id, title, done")
        .bind(new.checked_title()?)
        .fetch_one(&state.db)
        .await?;
    Ok((StatusCode::CREATED, Json(task)))
}

async fn list(State(state): State<AppState>) -> Result<Json<Vec<Task>>, AppError> {
    let tasks = sqlx::query_as("SELECT id, title, done FROM tasks ORDER BY id LIMIT 100")
        .fetch_all(&state.db)
        .await?;
    Ok(Json(tasks))
}

async fn read(State(state): State<AppState>, Path(id): Path<i64>) -> Result<Json<Task>, AppError> {
    sqlx::query_as("SELECT id, title, done FROM tasks WHERE id = ?")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .map(Json)
        .ok_or(AppError::NotFound)
}
