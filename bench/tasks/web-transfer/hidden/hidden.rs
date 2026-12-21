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

async fn service(balances: &[i64]) -> Service {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("w.db").display());
    let db = SqlitePool::connect(&url).await.unwrap();
    sqlx::migrate!().run(&db).await.unwrap();
    let s = Service { app: wallet::app(db), _dir: dir };
    for (i, balance) in balances.iter().enumerate() {
        assert_eq!(s.post("/accounts", json!({"id": i + 1, "balance": balance})).await, 201);
    }
    s
}

impl Service {
    async fn post(&self, path: &str, body: Value) -> u16 {
        let request = Request::post(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        self.app.clone().oneshot(request).await.unwrap().status().as_u16()
    }
    async fn transfer(&self, id: &str, from: i64, to: i64, amount: i64) -> u16 {
        self.post("/transfers", json!({"id": id, "from": from, "to": to, "amount": amount})).await
    }
    async fn balance(&self, id: i64) -> i64 {
        let request = Request::get(format!("/accounts/{id}")).body(Body::empty()).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice::<Value>(&bytes).unwrap()["balance"].as_i64().unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn moves_money() {
    let s = service(&[1000, 0]).await;
    assert_eq!(s.transfer("a", 1, 2, 300).await, 201);
    assert_eq!((s.balance(1).await, s.balance(2).await), (700, 300));
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_bad_requests() {
    let s = service(&[1000, 1000]).await;
    assert_eq!(s.transfer("a", 1, 2, 0).await, 422);
    assert_eq!(s.transfer("b", 1, 2, -5).await, 422);
    assert_eq!(s.transfer("c", 1, 1, 5).await, 422);
    assert_eq!((s.balance(1).await, s.balance(2).await), (1000, 1000));
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_accounts() {
    let s = service(&[1000]).await;
    assert_eq!(s.transfer("a", 1, 9, 5).await, 404);
    assert_eq!(s.transfer("b", 9, 1, 5).await, 404);
    assert_eq!(s.balance(1).await, 1000);
}

#[tokio::test(flavor = "multi_thread")]
async fn too_little_money_can_be_retried() {
    let s = service(&[100, 0, 500]).await;
    assert_eq!(s.transfer("a", 1, 2, 101).await, 409);
    assert_eq!((s.balance(1).await, s.balance(2).await), (100, 0));
    assert_eq!(s.transfer("b", 3, 1, 1).await, 201);
    assert_eq!(s.transfer("a", 1, 2, 101).await, 201);
    assert_eq!((s.balance(1).await, s.balance(2).await), (0, 101));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeat_moves_nothing() {
    let s = service(&[1000, 0]).await;
    assert_eq!(s.transfer("a", 1, 2, 600).await, 201);
    assert_eq!(s.transfer("a", 1, 2, 600).await, 200);
    assert_eq!(s.transfer("a", 1, 2, 601).await, 409);
    assert_eq!(s.transfer("a", 2, 1, 600).await, 409);
    assert_eq!(s.balance(2).await, 600);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_huge_amount_is_not_a_crash() {
    let s = service(&[1000, i64::MAX]).await;
    assert_eq!(s.transfer("a", 1, 2, i64::MAX).await, 409);
    assert_eq!(s.balance(1).await, 1000);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_id_many_times_at_once() {
    let s = service(&[10_000, 0]).await;
    let codes = join_all((0..30).map(|_| s.transfer("same", 1, 2, 100))).await;
    assert_eq!(codes.iter().filter(|c| **c == 201).count(), 1, "{codes:?}");
    assert_eq!(codes.iter().filter(|c| **c == 200).count(), 29, "{codes:?}");
    assert_eq!(s.balance(2).await, 100);
}

#[tokio::test(flavor = "multi_thread")]
async fn many_transfers_at_once_never_overdraw() {
    let s = service(&[1000, 1000]).await;
    let ids: Vec<String> = (0..60).map(|n| format!("t{n}")).collect();
    let codes = join_all(ids.iter().enumerate().map(|(n, id)| {
        if n % 6 == 0 { s.transfer(id, 2, 1, 50) } else { s.transfer(id, 1, 2, 50) }
    }))
    .await;
    assert!(codes.iter().all(|c| matches!(c, 201 | 409)), "{codes:?}");
    let (a, b) = (s.balance(1).await, s.balance(2).await);
    assert_eq!(a + b, 2000);
    assert!(a >= 0 && b >= 0);
    let out = codes.iter().enumerate().filter(|(n, c)| n % 6 != 0 && **c == 201).count() as i64;
    let back = codes.iter().enumerate().filter(|(n, c)| n % 6 == 0 && **c == 201).count() as i64;
    assert_eq!(a, 1000 - 50 * out + 50 * back);
}
