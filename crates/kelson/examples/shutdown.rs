//! Requests shutdown after a worker accepts a batch of orders.
//!
//! Run `cargo run -p kelson --example shutdown`. The service joins the worker
//! and logs the batch total before it exits. No signal is needed.

use std::process;

use kelson::{App, RunError};
use tokio::sync::oneshot;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    let app = App::new("shop");
    let stop = app.shutdown_handle();
    let (notify_started, worker_started) = oneshot::channel();

    let run = app.run_with(move |cx| async move {
        let permit = cx.lifecycle().try_admit().ok_or("admission closed")?;
        let worker = tokio::spawn(async move {
            let _permit = permit;
            let orders_in_cents = [1250, 750, 500];
            tracing::info!(orders = orders_in_cents.len(), "batch admitted");
            let _ = notify_started.send(());

            cx.closed().await;
            tracing::info!("admission closed, finishing the batch");

            orders_in_cents.into_iter().sum::<u32>()
        });

        let total_cents = worker.await?;
        tracing::info!(total_cents, "worker joined");

        Ok(())
    });

    // A request before the first poll would skip startup.
    tokio::pin!(run);
    let result = tokio::select! {
        result = &mut run => result,
        Ok(()) = worker_started => {
            tracing::info!("requesting shutdown");
            stop.request_shutdown();
            run.await
        }
    };

    match result {
        Err(RunError::Forced) => process::exit(130),
        other => other,
    }
}
