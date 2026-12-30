use std::time::Duration;

use kelson::http::axum::{
    Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
};
use kelson_error::{Error, Kind, Result};
use kelson_message::{CommandId, Dispatcher, Status};

use crate::jobs::BuildReport;

/// Builds the routes for submitting reports and checking job status.
pub fn routes(jobs: Dispatcher) -> Router {
    Router::new()
        .route("/reports/{account}", post(submit))
        .route("/jobs/{id}", get(status))
        .with_state(jobs)
}

// Leave time to try a restart. Use `send` to start real jobs at once.
const REPORT_DELAY: Duration = Duration::from_secs(5);

async fn submit(
    State(jobs): State<Dispatcher>,
    Path(account): Path<u32>,
) -> Result<(StatusCode, String)> {
    let id = jobs
        .send_after(BuildReport { account }, REPORT_DELAY)
        .await?;

    Ok((StatusCode::ACCEPTED, id.to_string()))
}

#[derive(Debug, Error)]
enum JobError {
    #[error(NotFound, "job not found")]
    NotFound,
}

async fn status(State(jobs): State<Dispatcher>, Path(id): Path<String>) -> Result<&'static str> {
    let id = CommandId::parse_str(&id).map_err(|_| Error::from_kind(Kind::InvalidArgument))?;
    let state = jobs.status(id).await?.ok_or(JobError::NotFound)?;

    Ok(match state {
        Status::Pending => "pending",
        Status::Running => "running",
        Status::Failed => "retrying",
        Status::Snoozed => "snoozed",
        Status::Succeeded => "succeeded",
        Status::Dead => "dead",
        Status::Expired => "expired",
        Status::Cancelled => "cancelled",
        _ => "unknown",
    })
}

#[cfg(test)]
mod tests;
