//! Shares one export slot between two callers.
//!
//! Run `cargo run -p kelson --example limited`. The second caller sees
//! `AtCapacity` while the slot is occupied and `Inactive` once admission closes.

use std::{num::NonZeroUsize, process};

use kelson::{
    App, RunError, TaskError,
    lifecycle::{AdmitError, ConcurrencyLimit},
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    let app = App::new("shop");
    let stop = app.shutdown_handle();

    let result = app
        .run_with(move |cx| async move {
            let exports = cx.lifecycle().limited(NonZeroUsize::MIN);
            let peer = exports.clone();

            let permit = exports.try_admit()?;
            tracing::info!("first export admitted");
            try_export(&peer)?;

            stop.request_shutdown();
            cx.closed().await;

            // Keep the slot occupied so only the admission state has changed.
            try_export(&peer)?;
            drop(permit);

            Ok(())
        })
        .await;

    match result {
        Err(RunError::Forced) => process::exit(130),
        other => other,
    }
}

fn try_export(limit: &ConcurrencyLimit) -> Result<(), TaskError> {
    match limit.try_admit() {
        Ok(_permit) => tracing::info!("export admitted"),
        Err(AdmitError::AtCapacity) => tracing::info!("AtCapacity, retry later"),
        Err(AdmitError::Inactive) => tracing::info!("Inactive, admission closed"),
        Err(error) => return Err(error.into()),
    }

    Ok(())
}
