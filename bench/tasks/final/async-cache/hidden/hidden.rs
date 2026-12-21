use cache::Cache;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;
use tokio::time::{Instant, advance, sleep, timeout};

const TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Default)]
struct Loads(Arc<AtomicUsize>);

impl Loads {
    fn count(&self) -> usize {
        self.0.load(SeqCst)
    }
    /// A load that takes `ms` and returns its own number.
    fn slow(&self, ms: u64) -> impl FnOnce() -> std::pin::Pin<Box<dyn Future<Output = Result<String, String>> + Send>> + Send + use<> {
        let n = self.0.clone();
        move || {
            Box::pin(async move {
                let n = n.fetch_add(1, SeqCst) + 1;
                sleep(Duration::from_millis(ms)).await;
                Ok(n.to_string())
            })
        }
    }
}

async fn soon<T>(f: impl Future<Output = T>) -> T {
    timeout(Duration::from_secs(30), f).await.expect("this call hangs")
}

#[tokio::test(start_paused = true)]
async fn remembers_until_the_ttl() {
    let (c, l) = (Cache::new(TTL), Loads::default());
    assert_eq!(soon(c.get("a", l.slow(10_000))).await.unwrap(), "1");
    advance(Duration::from_secs(55)).await; // 65 s after the start, 55 s after it arrived
    assert_eq!(soon(c.get("a", l.slow(1))).await.unwrap(), "1");
    advance(Duration::from_secs(6)).await;
    assert_eq!(soon(c.clone().get("a", l.slow(1))).await.unwrap(), "2");
}

#[tokio::test(start_paused = true)]
async fn many_callers_one_load() {
    let (c, l) = (Cache::new(TTL), Loads::default());
    let tasks: Vec<_> = (0..50)
        .map(|_| { let (c, f) = (c.clone(), l.slow(100)); tokio::spawn(async move { c.get("a", f).await }) })
        .collect();
    for t in tasks {
        assert_eq!(soon(t).await.unwrap().unwrap(), "1");
    }
    assert_eq!(l.count(), 1);
}

#[tokio::test(start_paused = true)]
async fn keys_do_not_wait_for_each_other() {
    let (c, l) = (Cache::new(TTL), Loads::default());
    let start = Instant::now();
    let (a, b) = soon(async { tokio::join!(c.get("a", l.slow(1000)), c.get("b", l.slow(1000))) }).await;
    assert!(a.is_ok() && b.is_ok());
    assert!(start.elapsed() < Duration::from_millis(1500));
}

#[tokio::test(start_paused = true)]
async fn errors_reach_all_waiters_and_are_forgotten() {
    let (c, l) = (Cache::new(TTL), Loads::default());
    let failing = || {
        let n = l.0.clone();
        move || async move {
            n.fetch_add(1, SeqCst);
            sleep(Duration::from_millis(100)).await;
            Err::<String, _>("down".to_string())
        }
    };
    let (a, b) = soon(async { tokio::join!(c.get("a", failing()), c.get("a", failing())) }).await;
    assert_eq!((a, b), (Err("down".into()), Err("down".into())));
    assert_eq!(l.count(), 1);
    assert_eq!(soon(c.get("a", l.slow(1))).await.unwrap(), "2");
}

#[tokio::test(start_paused = true)]
async fn a_panic_does_not_break_the_key() {
    let (c, l) = (Cache::new(TTL), Loads::default());
    let boom = || || async {
        sleep(Duration::from_millis(100)).await;
        panic!("boom")
    };
    let (a, b) = soon(async { tokio::join!(c.get("a", boom()), c.get("a", boom())) }).await;
    assert!(a.is_err() && b.is_err());
    assert_eq!(soon(c.get("a", l.slow(1))).await.unwrap(), "1");
}

#[tokio::test(start_paused = true)]
async fn the_first_caller_may_give_up() {
    let (c, l) = (Cache::new(TTL), Loads::default());
    let first = { let (c, f) = (c.clone(), l.slow(1000)); tokio::spawn(async move { c.get("a", f).await }) };
    sleep(Duration::from_millis(100)).await;
    let second = { let (c, f) = (c.clone(), l.slow(1000)); tokio::spawn(async move { c.get("a", f).await }) };
    sleep(Duration::from_millis(100)).await;
    first.abort();
    assert!(soon(second).await.unwrap().is_ok());
    assert!(l.count() <= 2);
    assert!(soon(c.get("a", l.slow(1))).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn everyone_gives_up_and_the_key_still_works() {
    let (c, l) = (Cache::new(TTL), Loads::default());
    assert!(timeout(Duration::from_millis(50), c.get("a", l.slow(1000))).await.is_err());
    assert!(soon(c.get("a", l.slow(1000))).await.is_ok());
    assert!(l.count() <= 2);
}

#[tokio::test(start_paused = true)]
async fn old_values_leave_the_memory() {
    // A megabyte per value: 3000 of them stay only if nothing is ever removed.
    let c = Cache::new(Duration::from_secs(1));
    for n in 0..3000 {
        soon(c.get(&n.to_string(), || async { Ok("x".repeat(1 << 20)) })).await.unwrap();
        advance(Duration::from_millis(500)).await;
    }
    assert!(peak_memory_mb() < 1000, "{} MB", peak_memory_mb());
}

/// Memory of this process, asked from the operating system.
fn peak_memory_mb() -> usize {
    let id = std::process::id().to_string();
    let run = |cmd: &str, args: &[&str]| {
        let out = std::process::Command::new(cmd).args(args).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let text = if cfg!(windows) {
        run("powershell", &["-NoProfile", "-Command", &format!("(Get-Process -Id {id}).PrivateMemorySize64 / 1KB")])
    } else {
        run("ps", &["-o", "rss=", "-p", &id])
    };
    text.trim().parse::<f64>().unwrap() as usize / 1024
}
