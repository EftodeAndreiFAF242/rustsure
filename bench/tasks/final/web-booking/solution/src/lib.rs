use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

pub fn app(db: SqlitePool) -> Router {
    Router::new()
        .route("/events", post(open))
        .route("/events/{id}", get(read))
        .route("/events/{id}/bookings", get(list).post(book))
        .route("/bookings/{id}", axum::routing::delete(cancel))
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
struct Event {
    id: i64,
    name: String,
    capacity: i64,
}

async fn open(
    State(db): State<SqlitePool>,
    Json(event): Json<Event>,
) -> Result<StatusCode, AppError> {
    sqlx::query("INSERT INTO events (id, name, capacity) VALUES (?, ?, ?)")
        .bind(event.id)
        .bind(event.name)
        .bind(event.capacity)
        .execute(&db)
        .await?;
    Ok(StatusCode::CREATED)
}

async fn read(
    State(db): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<Event>, AppError> {
    sqlx::query_as("SELECT id, name, capacity FROM events WHERE id = ?")
        .bind(id)
        .fetch_optional(&db)
        .await?
        .map(Json)
        .ok_or(AppError::NotFound)
}

#[derive(Serialize, sqlx::FromRow)]
struct Booking {
    id: i64,
    email: String,
    seats: i64,
}

#[derive(Deserialize)]
struct NewBooking {
    email: String,
    seats: i64,
}

async fn book(
    State(db): State<SqlitePool>,
    Path(event): Path<i64>,
    Json(new): Json<NewBooking>,
) -> Result<(StatusCode, Json<Booking>), AppError> {
    if !(1..=10).contains(&new.seats) || !new.email.contains('@') {
        return Err(AppError::Invalid);
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let capacity: i64 = sqlx::query_scalar("SELECT capacity FROM events WHERE id = ?")
        .bind(event)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
    let taken: i64 = sqlx::query_scalar("SELECT COALESCE(SUM(seats), 0) FROM bookings WHERE event_id = ?")
        .bind(event)
        .fetch_one(&mut *tx)
        .await?;
    if taken + new.seats > capacity {
        return Err(AppError::Conflict);
    }
    let booking = sqlx::query_as(
        "INSERT INTO bookings (event_id, email, person, seats) VALUES (?, ?, ?, ?) RETURNING id, email, seats",
    )
    .bind(event)
    .bind(&new.email)
    .bind(new.email.to_lowercase())
    .bind(new.seats)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match e.as_database_error() {
        Some(d) if d.is_unique_violation() => AppError::Conflict,
        _ => AppError::Database(e),
    })?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(booking)))
}

async fn cancel(State(db): State<SqlitePool>, Path(id): Path<i64>) -> Result<StatusCode, AppError> {
    let done = sqlx::query("DELETE FROM bookings WHERE id = ?").bind(id).execute(&db).await?;
    if done.rows_affected() == 0 { Err(AppError::NotFound) } else { Ok(StatusCode::NO_CONTENT) }
}

#[derive(Deserialize)]
struct Page {
    limit: Option<u32>,
    after: Option<i64>,
}

async fn list(
    State(db): State<SqlitePool>,
    Path(event): Path<i64>,
    Query(page): Query<Page>,
) -> Result<Json<Vec<Booking>>, AppError> {
    let rows = sqlx::query_as("SELECT id, email, seats FROM bookings WHERE event_id = ? AND id > ? ORDER BY id LIMIT ?")
        .bind(event)
        .bind(page.after.unwrap_or(0))
        .bind(page.limit.unwrap_or(50).min(100))
        .fetch_all(&db)
        .await?;
    Ok(Json(rows))
}
