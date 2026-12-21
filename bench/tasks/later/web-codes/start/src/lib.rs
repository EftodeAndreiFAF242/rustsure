use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

pub fn app(db: SqlitePool) -> Router {
    Router::new()
        .route("/codes", post(open))
        .route("/codes/{code}", get(read))
        .with_state(db)
}

pub enum AppError {
    NotFound,
    Database(sqlx::Error),
}

impl From<sqlx::Error> for AppError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        match self {
            Self::NotFound => StatusCode::NOT_FOUND.into_response(),
            Self::Database(error) => {
                eprintln!("database error: {error}");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }
}

#[derive(Serialize, Deserialize, sqlx::FromRow)]
struct Code {
    code: String,
    cents: i64,
    uses: i64,
}

async fn open(
    State(db): State<SqlitePool>,
    Json(new): Json<Code>,
) -> Result<StatusCode, AppError> {
    sqlx::query("INSERT INTO codes (code, cents, uses) VALUES (?, ?, ?)")
        .bind(new.code)
        .bind(new.cents)
        .bind(new.uses)
        .execute(&db)
        .await?;
    Ok(StatusCode::CREATED)
}

async fn read(
    State(db): State<SqlitePool>,
    Path(code): Path<String>,
) -> Result<Json<Code>, AppError> {
    sqlx::query_as("SELECT code, cents, uses FROM codes WHERE code = ?")
        .bind(code)
        .fetch_optional(&db)
        .await?
        .map(Json)
        .ok_or(AppError::NotFound)
}
