# Async and tokio

Use async for waiting on many things (network, timers). For computing, use threads or `rayon`. If the program handles one thing at a time, plain blocking code is simpler and fine.

## Most often wrong

- **A blocking call in a task** (`std::fs`, `std::thread::sleep`, hashing, long loops) stops every other task on that thread.
- **A lock held over an `.await`**, also a hidden one in the head of a `match` or `if let`.
- **A caller that goes away drops its future** at the last `.await`. Work that others wait for, or that must finish, belongs in its own task.
- **A panic in a spawned task is silent.** Await the `JoinHandle` and handle its error, or the ones who wait for the result wait for ever.
- **One task per item** of a list whose size you do not control. Set a limit.
- **`select!` loops that never end**, because one branch only waits.

## Never block the runtime

A task runs until its next `.await`. Whatever takes long between two awaits stops every other task on that thread.

| Blocking | Instead |
|---|---|
| `std::thread::sleep` | `tokio::time::sleep` |
| `std::fs`, `std::process`, `reqwest::blocking` | `tokio::fs`, `tokio::process`, async `reqwest` |
| password hashing, image work, big JSON, SQLite through `rusqlite` | `tokio::task::spawn_blocking` |
| a loop that computes for more than about 100 microseconds | `spawn_blocking`, or `rayon` with a `oneshot` for the result |

`spawn_blocking` cannot be cancelled once it runs, and shutdown waits for it. Do not use it for endless loops; those get their own `std::thread`.

## Locks

Use `std::sync::Mutex` for short, plain access to data and never hold it over an `.await`. Use `tokio::sync::Mutex` only if the lock must stay held across an await, such as around a connection. Better still, let one task own the thing and send it messages.

```rust
use std::{collections::HashMap, sync::{Arc, Mutex}};

#[derive(Clone, Default)]
struct Cache(Arc<Mutex<HashMap<u32, String>>>);

impl Cache {
    // No async here, so a guard can never cross an await by accident.
    fn get(&self, id: u32) -> Option<String> {
        self.0.lock().expect("no holder panics").get(&id).cloned()
    }
    fn put(&self, id: u32, value: String) {
        self.0.lock().expect("no holder panics").insert(id, value);
    }
}

async fn load(cache: &Cache, id: u32) -> String {
    if let Some(hit) = cache.get(id) {
        return hit;
    }
    let value = format!("row {id}"); // stands for a slow request
    cache.put(id, value.clone());
    value
}
# #[tokio::main(flavor = "current_thread")] async fn main() {
assert_eq!(load(&Cache::default(), 7).await, "row 7");
# }
```

Two tasks can both miss and both load. If the work must happen once per key, keep a `tokio::sync::OnceCell` per key in the map.

## Run things at the same time

- A fixed few: `tokio::try_join!(a, b)`. It stops at the first error and drops the rest.
- Many, with a limit: `buffer_unordered(n)` on a stream, or a `JoinSet` with a `Semaphore`. Never start one task per item of a list whose size you do not control.
- `for x in list { work(x).await }` runs one after the other. Often that is what you want; often it is an accident.

```rust
use futures::{StreamExt, TryStreamExt, stream};

async fn fetch(id: u32) -> Result<u32, String> {
    if id == 0 { Err("bad id".into()) } else { Ok(id * 10) }
}

async fn fetch_all(ids: Vec<u32>) -> Result<Vec<u32>, String> {
    stream::iter(ids)
        .map(fetch)
        .buffered(8) // at most 8 at once, results in input order
        .try_collect()
        .await
}
# #[tokio::main(flavor = "current_thread")] async fn main() {
assert_eq!(fetch_all(vec![1, 2]).await, Ok(vec![10, 20]));
assert!(fetch_all(vec![1, 0]).await.is_err());
# }
```

## Tasks

- `tokio::spawn` returns a handle. Dropping it does not stop the task; it only loses the result and any panic. Keep handles in a `JoinSet` and look at each result. Dropping a `JoinSet` aborts its tasks.
- Spawned tasks need `'static` data: `move` plus a clone of the `Arc` made before the `async move` block.

```rust
use tokio::task::JoinSet;

# #[tokio::main(flavor = "current_thread")] async fn main() {
let mut tasks = JoinSet::new();
for n in 0..3_u32 {
    tasks.spawn(async move { if n == 1 { panic!("boom") } else { n } });
}
let (mut good, mut crashed) = (0, 0);
while let Some(result) = tasks.join_next().await {
    match result {
        Ok(_) => good += 1,
        Err(e) if e.is_panic() => crashed += 1,
        Err(_) => {} // aborted
    }
}
assert_eq!((good, crashed), (2, 1));
# }
```

## Cancellation

Any future can be dropped at any `.await`: by `select!`, by `timeout`, or because the HTTP client hung up. Code after that await never runs.

- In a `select!` loop use only operations that are safe to cancel: `recv()`, `accept()`, `sleep`, `Interval::tick`, `CancellationToken::cancelled`. `read_exact`, `read_line` and `write_all` are not; a part of the data is lost. Create such a future once outside the loop, pin it and poll `&mut fut`.
- `else => break` in `select!` runs only when every branch is switched off. A branch that merely waits, such as `stop.cancelled()`, keeps the loop alive for ever. Write the exit condition yourself: `while open || !tasks.is_empty()`.
- Steps that must happen together (take money, write the order) go in one database transaction, or in a spawned task that the caller waits for.
- Clean up in `Drop`, not in lines after an await.

```rust
use std::time::Duration;
use tokio::{sync::mpsc, time};
use tokio_util::sync::CancellationToken;

/// Collects items and writes them every second, and once more at the end.
async fn worker(mut jobs: mpsc::Receiver<u32>, stop: CancellationToken) -> Vec<Vec<u32>> {
    let mut written = Vec::new();
    let mut batch = Vec::new();
    let mut tick = time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            job = jobs.recv() => match job {
                Some(job) => batch.push(job),
                None => break, // all senders are gone
            },
            _ = tick.tick() => if !batch.is_empty() {
                written.push(std::mem::take(&mut batch));
            },
            () = stop.cancelled() => break,
        }
    }
    // Take what was already accepted, so shutdown loses nothing.
    jobs.close();
    while let Some(job) = jobs.recv().await {
        batch.push(job);
    }
    if !batch.is_empty() {
        written.push(batch);
    }
    written
}
# #[tokio::main(flavor = "current_thread")] async fn main() {
let (tx, rx) = mpsc::channel(10);
let stop = CancellationToken::new();
tx.send(1).await.unwrap();
tx.send(2).await.unwrap();
stop.cancel();
assert_eq!(worker(rx, stop).await.concat(), [1, 2]);
# }
```

## Channels

| Channel | For |
|---|---|
| `mpsc::channel(n)` | work to one owner. The limit slows fast senders down; `unbounded` lets memory grow |
| `oneshot` | one answer to one request |
| `broadcast` | every listener gets every message; slow ones get `Lagged` and must handle it |
| `watch` | only the latest value matters: config, status |

`recv()` returns `None` only when all senders are dropped. A forgotten clone in the struct that owns the receiver keeps the loop alive forever. That is the usual reason for a program that never exits.

## Timeouts, retries, shutdown

- Put a timeout on every call that leaves the process.
- Retry only what is safe to repeat, a limited number of times, with growing pauses and some randomness.
- Shutdown: stop accepting, tell the tasks (`CancellationToken`), wait for them with a limit (`TaskTracker` or `JoinSet`), then exit.

## Tests

`#[tokio::test(start_paused = true)]` (tokio feature `test-util`) skips waiting: timers fire at once, in the right order. Never test with real sleeps; they are slow and still flaky.
