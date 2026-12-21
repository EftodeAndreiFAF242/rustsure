use axum::{Router, body::Body, http::Request};
use http_body_util::BodyExt;
use std::time::Duration;
use tower::ServiceExt;

fn app(delay: u64) -> Router {
    let mut state = notes::AppState::default();
    state.delay = Duration::from_millis(delay);
    notes::app(state)
}

async fn send(app: &Router, method: &str, path: &str, user: &str, body: String) -> (u16, String) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("x-user", user)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn notes_work() {
    let app = app(0);
    let note = r#"{"text":"hi"}"#;
    assert_eq!(send(&app, "GET", "/notes/1", "ana", String::new()).await.0, 404);
    assert_eq!(send(&app, "PUT", "/notes/1", "ana", note.into()).await.0, 204);
    assert_eq!(send(&app, "GET", "/notes/1", "ana", String::new()).await, (200, note.into()));
    assert_eq!(send(&app, "GET", "/notes/1", "ben", String::new()).await.0, 404);
    assert_eq!(send(&app, "GET", "/notes/1", "", String::new()).await.0, 401);
}

#[tokio::test]
async fn wildcard_route_works() {
    assert_eq!(send(&app(0), "GET", "/files/a/b.txt", "x", String::new()).await, (200, "file a/b.txt".into()));
}

#[tokio::test]
async fn timeout_keeps_its_status() {
    assert_eq!(send(&app(0), "GET", "/slow", "x", String::new()).await.0, 200);
    assert_eq!(send(&app(2000), "GET", "/slow", "x", String::new()).await.0, 408);
}

#[tokio::test]
async fn body_limit_keeps_its_status() {
    let big = format!(r#"{{"text":"{}"}}"#, "x".repeat(2000));
    assert_eq!(send(&app(0), "PUT", "/notes/1", "ana", big).await.0, 413);
}

fn manifest() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap()
}

#[test]
fn versions_are_current() {
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.lock")).unwrap();
    for (name, version) in [("axum", "0.8."), ("tower", "0.5."), ("tower-http", "0.7.")] {
        let versions: Vec<&str> = lock
            .split("[[package]]")
            .filter(|p| p.contains(&format!("\nname = \"{name}\"\n")))
            .map(|p| p.split("version = \"").nth(1).unwrap().split('"').next().unwrap())
            .collect();
        assert!(versions.iter().any(|v| v.starts_with(version)), "{name}: {versions:?}");
    }
    assert!(manifest().contains("edition = \"2024\""));
}

#[test]
fn nothing_is_left_over() {
    assert!(!manifest().contains("async-trait"));
    let lib = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs")).unwrap();
    assert!(!lib.contains("async_trait") && !lib.contains("allow(deprecated"));
    assert!(!lib.contains("TimeoutLayer::new("), "deprecated since tower-http 0.6");
}
