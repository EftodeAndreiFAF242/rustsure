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
        .route("/accounts", post(open))
        .route("/accounts/{id}", get(read))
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
struct Account {
    id: i64,
    balance: i64,
}

async fn open(
    State(db): State<SqlitePool>,
    Json(account): Json<Account>,
) -> Result<StatusCode, AppError> {
    sqlx::query("INSERT INTO accounts (id, balance) VALUES (?, ?)")
        .bind(account.id)
        .bind(account.balance)
        .execute(&db)
        .await?;
    Ok(StatusCode::CREATED)
}

async fn read(
    State(db): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<Account>, AppError> {
    sqlx::query_as("SELECT id, balance FROM accounts WHERE id = ?")
        .bind(id)
        .fetch_optional(&db)
        .await?
        .map(Json)
        .ok_or(AppError::NotFound)
}
