use kelson_error::{Error, Kind, Result};
use kelson_message::{Command, Cx, Handler};
use serde::{Deserialize, Serialize};

/// Report to build for one account.
#[derive(Command, Deserialize, Serialize)]
#[command(topic = "report.build", retry(max = 3))]
pub struct BuildReport {
    /// Account that requested the report.
    pub account: u32,
}

/// Handler for report jobs.
pub struct Reports;

impl Handler<BuildReport> for Reports {
    async fn handle(&self, cx: &mut Cx, job: BuildReport) -> Result<()> {
        // Simulate a temporary outage so the first retry is visible.
        if cx.meta().attempt == 1 {
            return Err(Error::from_kind(Kind::Unavailable));
        }

        tracing::info!(id = %cx.meta().id, account = job.account, "report built");

        Ok(())
    }
}

#[cfg(test)]
mod tests;
