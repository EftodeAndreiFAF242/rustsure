use runner::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, timeout};
use tokio_util::sync::CancellationToken;

fn queue(ids: std::ops::Range<u32>) -> mpsc::Receiver<u32> {
    let (tx, rx) = mpsc::channel(1000);
    ids.for_each(|id| tx.try_send(id).unwrap());
    rx
}

async fn within<T>(seconds: u64, f: impl Future<Output = T>) -> T {
    timeout(Duration::from_secs(seconds), f).await.expect("run did not return")
}

#[tokio::test(start_paused = true)]
async fn runs_everything_within_the_limit() {
    let (now, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (n, p) = (now.clone(), peak.clone());
    let start = Instant::now();
    let report = within(60, run(queue(0..20), 4, CancellationToken::new(), move |_| {
        let (n, p) = (n.clone(), p.clone());
        async move {
            p.fetch_max(n.fetch_add(1, SeqCst) + 1, SeqCst);
            sleep(Duration::from_secs(1)).await;
            n.fetch_sub(1, SeqCst);
            Ok(())
        }
    }))
    .await;
    assert_eq!(report.done, (0..20).collect::<Vec<_>>());
    assert_eq!(peak.load(SeqCst), 4);
    assert_eq!(start.elapsed().as_secs(), 5);
}

#[tokio::test(start_paused = true)]
async fn retries_with_pauses() {
    let calls = Arc::new(Mutex::new(HashMap::<u32, u32>::new()));
    let c = calls.clone();
    let start = Instant::now();
    let report = within(60, run(queue(0..3), 1, CancellationToken::new(), move |id| {
        let n = { let mut c = c.lock().unwrap(); let n = c.entry(id).or_default(); *n += 1; *n };
        async move { if n > id { Ok(()) } else { Err("no".into()) } }
    }))
    .await;
    assert_eq!(report, Report { done: vec![0, 1, 2], failed: vec![] });
    assert_eq!(start.elapsed().as_millis() / 10, 40);
}

#[tokio::test(start_paused = true)]
async fn gives_up_after_three_attempts() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let start = Instant::now();
    let report = within(60, run(queue(7..8), 2, CancellationToken::new(), move |_| {
        c.fetch_add(1, SeqCst);
        async { Err("no".into()) }
    }))
    .await;
    assert_eq!(report, Report { done: vec![], failed: vec![7] });
    assert_eq!(calls.load(SeqCst), 3);
    assert_eq!(start.elapsed().as_millis() / 10, 30);
}

#[tokio::test(start_paused = true)]
async fn slow_attempts_time_out() {
    let start = Instant::now();
    let report = within(60, run(queue(1..2), 2, CancellationToken::new(), |_| async {
        sleep(Duration::from_secs(3600)).await;
        Ok(())
    }))
    .await;
    assert_eq!(report.failed, [1]);
    assert_eq!(start.elapsed().as_millis() / 100, 153);
}

#[tokio::test(start_paused = true)]
async fn a_panic_fails_one_job_once() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let report = within(60, run(queue(0..5), 2, CancellationToken::new(), move |id| {
        if id == 2 { c.fetch_add(1, SeqCst); }
        async move { if id == 2 { panic!("boom") } else { Ok(()) } }
    }))
    .await;
    assert_eq!(report, Report { done: vec![0, 1, 3, 4], failed: vec![2] });
    assert_eq!(calls.load(SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn a_panic_before_the_future_exists_fails_one_job() {
    let report = within(60, run(queue(0..4), 2, CancellationToken::new(), |id| {
        assert!(id != 1, "boom");
        async { Ok(()) }
    }))
    .await;
    assert_eq!(report, Report { done: vec![0, 2, 3], failed: vec![1] });
}

#[tokio::test(start_paused = true)]
async fn stop_finishes_what_was_started() {
    let (tx, rx) = mpsc::channel(100);
    (0..10).for_each(|id| tx.try_send(id).unwrap());
    let stop = CancellationToken::new();
    let s = stop.clone();
    tokio::spawn(async move { sleep(Duration::from_millis(1500)).await; s.cancel(); });
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    let report = within(60, run(rx, 2, stop, move |id| {
        let first = id == 2 && t.fetch_add(1, SeqCst) == 0;
        async move {
            sleep(Duration::from_secs(1)).await;
            if first { Err("once".into()) } else { Ok(()) }
        }
    }))
    .await;
    assert_eq!(report, Report { done: vec![0, 1, 2, 3], failed: vec![] });
    drop(tx); // still open until here: stop must not wait for it
}

#[tokio::test(start_paused = true)]
async fn stop_while_idle_returns() {
    let (_tx, rx) = mpsc::channel::<u32>(1);
    let stop = CancellationToken::new();
    let s = stop.clone();
    tokio::spawn(async move { sleep(Duration::from_secs(1)).await; s.cancel(); });
    assert_eq!(within(5, run(rx, 3, stop, |_| async { Ok(()) })).await, Report::default());
}

#[tokio::test(start_paused = true)]
async fn leaves_waiting_jobs_in_the_channel() {
    let (tx, rx) = mpsc::channel(1);
    let handle = tokio::spawn(run(rx, 2, CancellationToken::new(), |_| async {
        sleep(Duration::from_secs(1)).await;
        Ok(())
    }));
    for id in 0..3 { tx.send(id).await.unwrap(); }
    // Two run and one waits in the channel, so a fourth has no room yet.
    sleep(Duration::from_millis(500)).await;
    assert!(tx.try_send(3).is_err());
    sleep(Duration::from_millis(1000)).await;
    assert!(tx.try_send(3).is_ok());
    drop(tx);
    assert_eq!(within(60, handle).await.unwrap().done, [0, 1, 2, 3]);
}
