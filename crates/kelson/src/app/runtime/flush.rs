use std::{
    thread,
    time::{Duration, Instant},
};

use tokio::sync::oneshot;

use super::budget::Budget;

// Only the shutdown budget cuts the wait short. A false flush result can mean
// either an immediate rejection or a timeout at the writer's own limit.
pub async fn flush_stderr(
    budget: &mut Budget,
    flush: impl FnOnce(Duration) -> bool + Send + 'static,
) {
    const FLUSH_LIMIT: Duration = Duration::from_secs(1);

    if budget.remaining(FLUSH_LIMIT).is_zero() {
        return;
    }

    let (done, wait) = oneshot::channel();
    // Thread startup counts against the real-time limit even when Tokio time is paused.
    let start = Instant::now();
    let worker = thread::Builder::new()
        .name("kelson-stderr-flush".into())
        .spawn(move || {
            let elapsed = start.elapsed();
            if elapsed < FLUSH_LIMIT {
                let _ = flush(FLUSH_LIMIT - elapsed);
            }

            let _ = done.send(());
        });
    if worker.is_ok() {
        let _ = budget.wait(wait).await;
    }
}

#[cfg(test)]
mod tests;
