# Web backends

Default stack: `axum` 0.8, `tokio`, `sqlx` 0.9, `serde`, `tower-http` 0.7, `tracing`, `thiserror`. If the project already uses something else, stay with it. The starter in `assets/axum-service/` shows the shape, the errors, the limits, the shutdown and the tests.

## Most often wrong

- **Read, decide, write in separate statements.** Two requests at the same moment both pass the check: the last item is sold twice, a balance goes below zero. Decide inside one SQL statement, let a `UNIQUE` constraint decide, or take the write lock first (see Database). A plain transaction does not prevent it.
- **Not testing that.** Send the same request 20 times at once and count the successes.
- **Wrong status.** A missing row is 404, a duplicate 409, bad input 422. A 500 is only for our own faults, and its cause goes to the log, not to the client.
- **A list without limits.** Page it, and cap the page size at both ends: in SQLite `LIMIT -1` means everything.
- **Old names from memory.** See the table of versions below, and use `rustsure api`.

## Shape

```text
src/main.rs     read settings, start, shut down. Nothing else.
src/lib.rs      AppState and app(state) -> Router, so tests need no port
src/error.rs    one AppError that turns into a response
src/<topic>.rs  routes(), request and response types, handlers, queries
migrations/     SQL files, run at start
tests/api.rs    requests through the whole router
```

Add a service or repository layer when a handler gets hard to read, not before.

## Versions that trip people up

| Old | Now |
|---|---|
| axum 0.7 paths `/users/:id`, `/*rest` | `/users/{id}`, `/{*rest}`. The old form panics when the router is built |
| `axum::Server::bind(..)` | `TcpListener::bind(..)` and `axum::serve(listener, app)` |
| `#[async_trait]` on `FromRequestParts` | plain `async fn` |
| `TimeoutLayer::new(d)` | `TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, d)` |
| sqlx: `query(&format!(..))` | does not compile in 0.9: SQL must be `&'static str`. Use `.bind()` or `QueryBuilder`; `AssertSqlSafe(..)` only for text without user input |

Look up anything else with `rustsure api`.

## Handlers

- The extractor that reads the body (`Json`, `Form`, `Bytes`) goes last. At most one per handler.
- All arguments must be extractors and the return type must implement `IntoResponse`. If "the trait `Handler` is not implemented" appears, put `#[axum::debug_handler]` on the function; the message then names the real cause.
- Return `Result<_, AppError>` and use `?`.
- Bad JSON gives 400, 415 or 422 as plain text by default. If clients expect your JSON error shape, take `Result<Json<T>, JsonRejection>` or write a small extractor.

```rust
use axum::{Json, Router, extract::{Path, State}, http::StatusCode, response::{IntoResponse, Response}, routing::get};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone)]
struct AppState { names: Arc<HashMap<u32, String>> }

enum AppError { NotFound }

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        match self {
            Self::NotFound => (StatusCode::NOT_FOUND, Json(serde_json::json!({"error": "not found"}))).into_response(),
        }
    }
}

async fn name(State(state): State<AppState>, Path(id): Path<u32>) -> Result<Json<String>, AppError> {
    state.names.get(&id).cloned().map(Json).ok_or(AppError::NotFound)
}

fn app(state: AppState) -> Router {
    Router::new().route("/names/{id}", get(name)).with_state(state)
}
# #[tokio::main(flavor = "current_thread")] async fn main() {
use tower::ServiceExt; // for `oneshot`
let app = app(AppState { names: Arc::new(HashMap::from([(1, "Ana".into())])) });
let request = axum::http::Request::get("/names/2").body(axum::body::Body::empty()).unwrap();
assert_eq!(app.oneshot(request).await.unwrap().status(), StatusCode::NOT_FOUND);
# }
```

## Middleware

The layer added last runs first. `.layer()` covers only the routes added before it. `route_layer` runs only when a route matches, which is right for authentication (unknown paths stay 404).

For logged-in users, write an extractor. A handler that takes `CurrentUser` cannot be reached without one:

```rust
use axum::{extract::FromRequestParts, http::{StatusCode, header, request::Parts}};

struct CurrentUser { id: i64 }

impl<S: Send + Sync> FromRequestParts<S> for CurrentUser {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, StatusCode> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or(StatusCode::UNAUTHORIZED)?;
        // Stands for a lookup of the hashed token in the database.
        if token == "test-token" { Ok(Self { id: 1 }) } else { Err(StatusCode::UNAUTHORIZED) }
    }
}
```

## Database

- One pool, created at start, cloned into the state. Not one connection per request.
- Values go through `.bind()`. For a list, use `QueryBuilder::push_bind` or, in Postgres, `= ANY($1)`. Column names cannot be bound; match user input against a fixed list.
- Several writes that belong together go in one transaction. Dropping it without `commit()` rolls back, so `?` in the middle is safe.
- Never read, compute and write back in separate statements: two requests lose one update. Let SQL do it, and check how many rows changed:

```sql
UPDATE accounts SET balance = balance - $1 WHERE id = $2 AND balance >= $1
```

- When one statement cannot decide, take the lock before you read. SQLite: `db.begin_with("BEGIN IMMEDIATE")`. Postgres: `SELECT .. FOR UPDATE` on the row that everybody shares.
- Uniqueness: rely on the `UNIQUE` constraint and turn its error into 409. Checking first has a gap.

```rust
fn is_duplicate(error: &sqlx::Error) -> bool {
    error.as_database_error().is_some_and(|e| e.is_unique_violation())
}
```

- `fetch_optional` and `None` mean 404. `fetch_one` turns a missing row into an error, and that becomes a 500.
- `query!` macros check SQL at build time, but the build then needs a database or the `.sqlx` folder from `cargo sqlx prepare`. `query_as` with a `FromRow` struct needs neither; cover it with tests.
- Do not hold a transaction or pooled connection while you wait for another service. The pool runs dry and everything stops.
- SQLite in tests: `sqlite::memory:` needs `max_connections(1)`. With more, requests at the same time can fail with `database is deadlocked`. In production turn on WAL mode.

## Before it faces the internet

- Timeout, body size limit and, where needed, a rate limit. Page every list; cap the page size.
- Hash passwords with `argon2` inside `spawn_blocking`. Compare secrets in constant time (`subtle`).
- Check ownership in the query itself: `WHERE id = $1 AND owner_id = $2`. Return 404, not 403, so that ids do not leak.
- Log the cause of a 500 and send the client a neutral message.
- CORS: name the allowed origins. `CorsLayer::permissive()` is for development.
- URLs from users that the server will fetch can point to your internal network. Allow known hosts only.
- Shut down gracefully on SIGTERM, or every deploy cuts requests off. Set a limit for it: one client that never finishes its request holds up `with_graceful_shutdown` for ever.

## Tests

Send requests through `app(state)` with `tower::ServiceExt::oneshot`. For each route cover: success, invalid input, not found, not allowed. For anything that counts or books, also send the same request twice at the same time.

Docker: build with `cargo build --release --locked` in one stage and copy the binary into a small image (`debian:stable-slim`, `distroless/cc`). Copy `Cargo.toml` and `Cargo.lock` first so dependencies are cached.
