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
        .route("/codes/{code}/redeem", post(redeem))
        .route("/customers/{customer}", get(customer))
        .with_state(db)
}

pub enum AppError {
    NotFound,
    Invalid,
    Conflict,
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
            Self::Invalid => StatusCode::UNPROCESSABLE_ENTITY.into_response(),
            Self::Conflict => StatusCode::CONFLICT.into_response(),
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

#[derive(Deserialize)]
struct Redeem {
    customer: String,
}

#[derive(Serialize)]
struct Money {
    customer: String,
    cents: i64,
}

async fn redeem(
    State(db): State<SqlitePool>,
    Path(code): Path<String>,
    Json(Redeem { customer }): Json<Redeem>,
) -> Result<(StatusCode, Json<Money>), AppError> {
    if customer.trim().is_empty() {
        return Err(AppError::Invalid);
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let code: Code = sqlx::query_as("SELECT code, cents, uses FROM codes WHERE code = ? COLLATE NOCASE")
        .bind(code)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
    let used: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM redeemed WHERE code = ?")
        .bind(&code.code)
        .fetch_one(&mut *tx)
        .await?;
    if used >= code.uses {
        return Err(AppError::Conflict);
    }
    sqlx::query("INSERT INTO redeemed (code, customer, cents) VALUES (?, ?, ?)")
        .bind(&code.code)
        .bind(&customer)
        .bind(code.cents)
        .execute(&mut *tx)
        .await
        .map_err(|e| match e.as_database_error() {
            Some(d) if d.is_unique_violation() => AppError::Conflict,
            _ => AppError::Database(e),
        })?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(Money { customer, cents: code.cents })))
}

async fn customer(State(db): State<SqlitePool>, Path(customer): Path<String>) -> Result<Json<Money>, AppError> {
    let cents = sqlx::query_scalar("SELECT COALESCE(SUM(cents), 0) FROM redeemed WHERE customer = ?")
        .bind(&customer)
        .fetch_one(&db)
        .await?;
    Ok(Json(Money { customer, cents }))
}
