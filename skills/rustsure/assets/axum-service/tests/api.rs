//! Sends real requests through the whole router, without a network.

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use axum_service::{AppState, app};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::sqlite::SqlitePoolOptions;
use tower::ServiceExt;

async fn test_app() -> Router {
    // Connections to one database in memory lock each other out, so keep exactly one.
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!().run(&db).await.unwrap();
    app(AppState { db })
}

async fn send(app: &Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn creates_and_reads_back_a_task() {
    let app = test_app().await;
    let (status, task) = send(&app, "POST", "/tasks", Some(json!({"title": " buy milk "}))).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(task, json!({"id": 1, "title": "buy milk", "done": false}));

    assert_eq!(
        send(&app, "GET", "/tasks/1", None).await,
        (StatusCode::OK, task.clone())
    );
    assert_eq!(send(&app, "GET", "/tasks", None).await.1, json!([task]));
}

#[tokio::test]
async fn unknown_task_is_404() {
    let (status, body) = send(&test_app().await, "GET", "/tasks/9", None).await;
    assert_eq!(
        (status, body),
        (StatusCode::NOT_FOUND, json!({"error": "not found"}))
    );
}

#[tokio::test]
async fn bad_input_is_rejected() {
    let app = test_app().await;
    for body in [
        json!({"title": "  "}),
        json!({"title": "x".repeat(201)}),
        json!({"titel": "x"}),
    ] {
        let (status, _) = send(&app, "POST", "/tasks", Some(body.clone())).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    assert_eq!(send(&app, "GET", "/tasks", None).await.1, json!([]));
}
