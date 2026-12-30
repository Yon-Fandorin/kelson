//! Runs a service that finishes its admitted work after Ctrl+C. Start it with
//! `cargo run -p kelson --example service`.

use std::{process, time::Duration};

use kelson::{App, RunError};
use tokio::time;
use tracing::Instrument;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    let result = App::new("shop")
        .run_with(|cx| async move {
            tracing::info!(service = cx.name(), "ready");
            cx.closed().await;
            tracing::info!("admission closed");

            // Finish the work already admitted before returning the permit.
            time::sleep(Duration::from_millis(50))
                .instrument(tracing::info_span!("finish_order"))
                .await;
            tracing::info!("work complete");

            Ok(())
        })
        .await;

    match result {
        Err(RunError::Forced) => process::exit(130),
        other => other,
    }
}
