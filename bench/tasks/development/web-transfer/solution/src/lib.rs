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
        .route("/transfers", post(transfer))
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

#[derive(Deserialize)]
struct Transfer {
    id: String,
    from: i64,
    to: i64,
    amount: i64,
}

async fn transfer(
    State(db): State<SqlitePool>,
    Json(t): Json<Transfer>,
) -> Result<StatusCode, AppError> {
    if t.amount <= 0 || t.from == t.to {
        return Err(AppError::Invalid);
    }
    // Take the write lock now. A transaction that reads first and writes later
    // fails with "database is locked" when another one got in between.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let known: Option<(i64, i64, i64)> =
        sqlx::query_as("SELECT from_account, to_account, amount FROM transfers WHERE id = ?")
            .bind(&t.id)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(old) = known {
        return if old == (t.from, t.to, t.amount) {
            Ok(StatusCode::OK)
        } else {
            Err(AppError::Conflict)
        };
    }
    let mut balances = [0_i64; 2];
    for (balance, id) in balances.iter_mut().zip([t.from, t.to]) {
        *balance = sqlx::query_scalar("SELECT balance FROM accounts WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(AppError::NotFound)?;
    }
    if balances[0] < t.amount {
        return Err(AppError::Conflict);
    }
    let received = balances[1].checked_add(t.amount).ok_or(AppError::Conflict)?;
    for (id, balance) in [(t.from, balances[0] - t.amount), (t.to, received)] {
        sqlx::query("UPDATE accounts SET balance = ? WHERE id = ?")
            .bind(balance)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("INSERT INTO transfers (id, from_account, to_account, amount) VALUES (?, ?, ?, ?)")
        .bind(&t.id)
        .bind(t.from)
        .bind(t.to)
        .bind(t.amount)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::CREATED)
}
