//! Selection and pagination for journal deliveries.

use std::{sync::Arc, time::SystemTime};

use uuid::Uuid;

use crate::{ErrorRecord, Status};

/// A page from one journal group, for example `JobQuery::new("mail").status(Status::Dead)`.
#[derive(Clone, Debug)]
#[must_use]
pub struct JobQuery {
    group: String,
    status: Option<Status>,
    after: u64,
    limit: u32,
}

impl JobQuery {
    /// Selects up to 100 deliveries in order with `JobQuery::new("mail")`.
    pub fn new(group: impl Into<String>) -> Self {
        Self {
            group: group.into(),
            status: None,
            after: 0,
            limit: 100,
        }
    }

    /// Restricts results to one state, as in `query.status(Status::Pending)`.
    pub fn status(mut self, status: Status) -> Self {
        self.status = Some(status);

        self
    }

    /// Continues after the last sequence, as in `query.after(job.seq)`.
    pub fn after(mut self, seq: u64) -> Self {
        self.after = seq;

        self
    }

    /// Caps the page size with `query.limit(50)`.
    pub fn limit(mut self, limit: u32) -> Self {
        self.limit = limit;

        self
    }
}

pub fn page(query: &JobQuery) -> Option<(&str, Option<Status>, i64, u32)> {
    let after = i64::try_from(query.after).ok()?;

    Some((&query.group, query.status, after, query.limit))
}

/// One journal delivery returned by `app.jobs(query).await?`.
#[derive(Debug)]
#[non_exhaustive]
pub struct Job {
    /// Original message ID.
    pub id: Uuid,

    /// Journal sequence and pagination cursor.
    pub seq: u64,

    /// Subscriber group.
    pub group: String,

    /// Original topic.
    pub topic: String,

    /// Message schema version.
    pub version: u32,

    /// Current delivery state.
    pub status: Status,

    /// One-based attempt number.
    pub attempt: u32,

    /// Earliest wall time for delivery.
    pub ready_at: SystemTime,

    /// Whether a dead delivery still holds its ordering key.
    pub blocks_key: bool,

    /// Most recent stored failure, which may contain sensitive details.
    pub last_error: Option<Arc<ErrorRecord>>,
}
