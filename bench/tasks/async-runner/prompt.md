Implement `run` in `src/lib.rs`. Keep its signature.

- It takes job ids from the channel and calls `work(id)` for each, with at most `limit` jobs in progress at the same time. While all places are taken it leaves new ids in the channel, so that senders are slowed down.
- An attempt that returns `Err` or takes longer than 5 seconds has failed. A job gets up to 3 attempts, with a pause of 100 ms after the first and 200 ms after the second. A job that waits for its next attempt still counts as in progress.
- A panic in `work` makes that job failed at once, without another attempt. It must not disturb the other jobs.
- `run` returns when the channel is closed and all jobs are finished.
- When `stop` is cancelled, `run` takes no more ids from the channel. Jobs in progress finish normally, with their remaining attempts, and then `run` returns.
- Every id that was taken from the channel is in the report exactly once.
