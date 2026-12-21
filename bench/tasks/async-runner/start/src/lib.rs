use std::future::Future;

use tokio::sync::mpsc;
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
    jobs: mpsc::Receiver<JobId>,
    limit: usize,
    stop: CancellationToken,
    work: F,
) -> Report
where
    F: Fn(JobId) -> Fut + Clone + Send + 'static,
    Fut: Future<Output = Result<(), String>> + Send + 'static,
{
    let _ = (jobs, limit, stop, work);
    todo!()
}
