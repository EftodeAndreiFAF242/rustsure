use std::{collections::HashMap, future::Future, time::Duration};

use tokio::{sync::mpsc, task::JoinSet, time};
use tokio_util::sync::CancellationToken;

pub type JobId = u32;

/// What happened to each accepted job. Both lists are sorted.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub done: Vec<JobId>,
    pub failed: Vec<JobId>,
}

/// Runs jobs from `jobs` until the channel closes or `stop` is cancelled.
pub async fn run<F, Fut>(
    mut jobs: mpsc::Receiver<JobId>,
    limit: usize,
    stop: CancellationToken,
    work: F,
) -> Report
where
    F: Fn(JobId) -> Fut + Clone + Send + 'static,
    Fut: Future<Output = Result<(), String>> + Send + 'static,
{
    let mut tasks = JoinSet::new();
    let mut ids = HashMap::new();
    let mut report = Report::default();
    let mut open = true;
    while open || !tasks.is_empty() {
        tokio::select! {
            biased;
            () = stop.cancelled(), if open => open = false,
            Some(result) = tasks.join_next_with_id() => {
                let (task, ok) = match result {
                    Ok((task, ok)) => (task, ok),
                    Err(error) => (error.id(), false),
                };
                if let Some(id) = ids.remove(&task) {
                    if ok { report.done.push(id) } else { report.failed.push(id) }
                }
            }
            job = jobs.recv(), if open && tasks.len() < limit => match job {
                Some(id) => {
                    let work = work.clone();
                    let handle = tasks.spawn(async move { attempts(id, work).await });
                    ids.insert(handle.id(), id);
                }
                None => open = false,
            },
        }
    }
    report.done.sort_unstable();
    report.failed.sort_unstable();
    report
}

async fn attempts<F, Fut>(id: JobId, work: F) -> bool
where
    F: Fn(JobId) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    for pause in [Some(100), Some(200), None] {
        if let Ok(Ok(())) = time::timeout(Duration::from_secs(5), work(id)).await {
            return true;
        }
        if let Some(ms) = pause {
            time::sleep(Duration::from_millis(ms)).await;
        }
    }
    false
}
