//! Checks for missing handlers and prunes the attached journal once an hour.

use std::time::Duration;

use tracing::warn;

use super::settings::Settings;
use crate::{Result, Retention};

pub async fn maintain(settings: &Settings, retention: Retention) -> Result<()> {
    if let Some(store) = &settings.dispatch.journal {
        let clock = &settings.dispatch.clock;
        loop {
            // The check only informs operators, so a busy journal must not stop the worker.
            if let Err(error) = settings.dispatch.warn_missing(store).await {
                warn!(
                    target: "kelson_message::worker::run",
                    %error,
                    "could not check for subscriptions without a handler"
                );
            }

            store.prune(retention).await?;
            clock.sleep(Duration::from_hours(1)).await;
        }
    }

    Ok(())
}
