use axum::{Router, body::Body, http::Request};
use futures::future::join_all;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use tower::ServiceExt;

struct Service {
    app: Router,
    _dir: tempfile::TempDir,
}

/// A service with the given codes: name, cents, uses.
async fn service(codes: &[(&str, i64, i64)]) -> Service {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("c.db").display());
    let db = SqlitePool::connect(&url).await.unwrap();
    sqlx::migrate!().run(&db).await.unwrap();
    let s = Service { app: codes::app(db), _dir: dir };
    for (code, cents, uses) in codes {
        assert_eq!(s.send("POST", "/codes", json!({"code": code, "cents": cents, "uses": uses})).await.0, 201);
    }
    s
}

impl Service {
    async fn send(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .body(if body.is_null() { Body::empty() } else { Body::from(body.to_string()) })
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
    async fn redeem(&self, code: &str, customer: &str) -> u16 {
        self.send("POST", &format!("/codes/{code}/redeem"), json!({"customer": customer})).await.0
    }
    async fn cents(&self, customer: &str) -> Value {
        let (status, body) = self.send("GET", &format!("/customers/{customer}"), Value::Null).await;
        assert_eq!(status, 200);
        body["cents"].clone()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn redeems() {
    let s = service(&[("XMAS", 500, 3), ("NEW", 250, 3)]).await;
    let answer = s.send("POST", "/codes/XMAS/redeem", json!({"customer": "a"})).await;
    assert_eq!(answer, (201, json!({"customer": "a", "cents": 500})));
    assert_eq!(s.redeem("NEW", "a").await, 201);
    assert_eq!(s.cents("a").await, 750);
    assert_eq!(s.cents("b").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses() {
    let s = service(&[("XMAS", 500, 2)]).await;
    assert_eq!(s.redeem("NOPE", "a").await, 404);
    assert_eq!(s.redeem("XMAS", "").await, 422);
    assert_eq!(s.redeem("XMAS", "a").await, 201);
    assert_eq!(s.redeem("XMAS", "a").await, 409);
    assert_eq!(s.redeem("XMAS", "b").await, 201);
    assert_eq!(s.redeem("XMAS", "c").await, 409);
    assert_eq!(s.cents("a").await, 500);
}

#[tokio::test(flavor = "multi_thread")]
async fn case_does_not_matter() {
    let s = service(&[("Xmas", 500, 5)]).await;
    assert_eq!(s.redeem("xMAS", "a").await, 201);
    assert_eq!(s.redeem("XMAS", "a").await, 409);
}

#[tokio::test(flavor = "multi_thread")]
async fn never_used_too_often() {
    let s = service(&[("XMAS", 500, 7)]).await;
    let names: Vec<String> = (0..40).map(|n| format!("c{n}")).collect();
    let codes = join_all(names.iter().map(|n| s.redeem("XMAS", n))).await;
    assert_eq!(codes.iter().filter(|c| **c == 201).count(), 7, "{codes:?}");
    assert_eq!(codes.iter().filter(|c| **c == 409).count(), 33, "{codes:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_customer_many_times_at_once() {
    let s = service(&[("XMAS", 500, 100)]).await;
    let codes = join_all((0..30).map(|_| s.redeem("XMAS", "a"))).await;
    assert_eq!(codes.iter().filter(|c| **c == 201).count(), 1, "{codes:?}");
    assert_eq!(codes.iter().filter(|c| **c == 409).count(), 29, "{codes:?}");
    assert_eq!(s.cents("a").await, 500);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_try_costs_no_use() {
    let s = service(&[("XMAS", 500, 2)]).await;
    assert_eq!(s.redeem("XMAS", "a").await, 201);
    join_all((0..10).map(|_| s.redeem("XMAS", "a"))).await;
    assert_eq!(s.redeem("XMAS", "b").await, 201);
}
