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

async fn service(capacities: &[i64]) -> Service {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("b.db").display());
    let db = SqlitePool::connect(&url).await.unwrap();
    sqlx::migrate!().run(&db).await.unwrap();
    let s = Service { app: booking::app(db), _dir: dir };
    for (i, capacity) in capacities.iter().enumerate() {
        let event = json!({"id": i + 1, "name": "e", "capacity": capacity});
        assert_eq!(s.send("POST", "/events", event).await.0, 201);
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
    async fn book(&self, event: i64, email: &str, seats: i64) -> u16 {
        self.send("POST", &format!("/events/{event}/bookings"), json!({"email": email, "seats": seats})).await.0
    }
    async fn list(&self, path: &str) -> Vec<Value> {
        let (status, body) = self.send("GET", path, Value::Null).await;
        assert_eq!(status, 200, "{path}");
        body.as_array().unwrap().clone()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn books_and_lists() {
    let s = service(&[10, 10]).await;
    let (status, booking) = s.send("POST", "/events/1/bookings", json!({"email": "ana@example.com", "seats": 2})).await;
    assert_eq!(status, 201);
    assert_eq!((&booking["email"], &booking["seats"]), (&json!("ana@example.com"), &json!(2)));
    assert_eq!(s.book(2, "ben@example.com", 1).await, 201);
    assert_eq!(s.list("/events/1/bookings").await, [booking]);
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_bad_input() {
    let s = service(&[100]).await;
    for seats in [0, -1, 11, i64::MAX] {
        assert_eq!(s.book(1, "a@x", seats).await, 422, "{seats}");
    }
    assert_eq!(s.book(1, "nobody", 1).await, 422);
    assert_eq!(s.book(9, "a@x", 1).await, 404);
    assert!(s.list("/events/1/bookings").await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn one_booking_per_person_and_event() {
    let s = service(&[100, 100]).await;
    assert_eq!(s.book(1, "ana@example.com", 1).await, 201);
    assert_eq!(s.book(1, "Ana@Example.COM", 1).await, 409);
    assert_eq!(s.book(2, "ana@example.com", 1).await, 201);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_frees_the_seats() {
    let s = service(&[4]).await;
    let (_, b) = s.send("POST", "/events/1/bookings", json!({"email": "a@x", "seats": 3})).await;
    assert_eq!(s.book(1, "b@x", 2).await, 409);
    let path = format!("/bookings/{}", b["id"]);
    assert_eq!(s.send("DELETE", &path, Value::Null).await.0, 204);
    assert_eq!(s.send("DELETE", &path, Value::Null).await.0, 404);
    assert_eq!(s.book(1, "b@x", 4).await, 201);
    assert_eq!(s.book(1, "a@x", 1).await, 409);
}

#[tokio::test(flavor = "multi_thread")]
async fn never_overbooked() {
    let s = service(&[25]).await;
    let mails: Vec<String> = (0..40).map(|n| format!("p{n}@x")).collect();
    let codes = join_all(mails.iter().map(|m| s.book(1, m, 2))).await;
    assert!(codes.iter().all(|c| matches!(c, 201 | 409)), "{codes:?}");
    assert_eq!(codes.iter().filter(|c| **c == 201).count(), 12, "{codes:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_person_many_times_at_once() {
    let s = service(&[100]).await;
    let codes = join_all((0..30).map(|_| s.book(1, "a@x", 1))).await;
    assert_eq!(codes.iter().filter(|c| **c == 201).count(), 1, "{codes:?}");
    assert_eq!(codes.iter().filter(|c| **c == 409).count(), 29, "{codes:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn pages() {
    let s = service(&[1000]).await;
    for n in 0..120 {
        assert_eq!(s.book(1, &format!("p{n}@x"), 1).await, 201);
    }
    assert_eq!(s.list("/events/1/bookings").await.len(), 50);
    assert_eq!(s.list("/events/1/bookings?limit=1000").await.len(), 100);
    let first = s.list("/events/1/bookings?limit=70").await;
    let second = s.list(&format!("/events/1/bookings?limit=70&after={}", first[69]["id"])).await;
    assert_eq!((first.len(), second.len()), (70, 50));
    assert_eq!(second[0]["email"], "p70@x");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_negative_limit_is_not_everything() {
    let s = service(&[1000]).await;
    for n in 0..101 {
        assert_eq!(s.book(1, &format!("p{n}@x"), 1).await, 201);
    }
    // In SQLite, LIMIT -1 means no limit.
    let (status, body) = s.send("GET", "/events/1/bookings?limit=-1", Value::Null).await;
    assert!(matches!(status, 400 | 422) || body.as_array().unwrap().len() <= 100, "{status}");
}
