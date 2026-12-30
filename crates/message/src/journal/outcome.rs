//! Applies cancellation, expiry and failure limits to a delivery outcome.

use std::sync::Arc;

use kelson_error::Code;

use super::{size::MAX_BYTES, timestamp::after};
use crate::{
    Error, ErrorRecord, Kind, Result,
    delivery::{DEAD, logged_group},
    store::Outcome,
};

// Keep only the delivery coordinates and error classification until the transaction commits.
pub struct Unreadable {
    group: String,
    seq: i64,
    kind: Kind,
    code: Code<'static>,
}

impl Unreadable {
    pub fn new(group: &str, seq: i64, error: &Error) -> Self {
        Self {
            group: logged_group(group).to_owned(),
            seq,
            kind: error.kind(),
            code: error.code(),
        }
    }

    pub fn warn(self) {
        tracing::warn!(name: DEAD, target: "kelson::message", event_name = DEAD, queue = "journal",
            group = self.group, seq = self.seq, kind = self.kind.as_str(),
            code = %self.code, blocked = false, cause = "unreadable_message",
            "a queued delivery is now dead");
    }
}

// A cancellation request permits on-time success or final failure, but never another attempt.
pub fn effective(outcome: &Outcome, cancel: bool, elapsed: bool) -> &Outcome {
    match outcome {
        Outcome::Retry { .. } | Outcome::Snoozed(_) | Outcome::Expired if cancel => {
            &Outcome::Cancelled
        },
        _ if elapsed && cancel => &Outcome::Cancelled,
        _ if elapsed => &Outcome::Expired,
        other => other,
    }
}

pub fn failure(
    outcome: &Outcome,
    error: &ErrorRecord,
    attempt: i64,
    now: i64,
    replacement: &mut Option<Arc<ErrorRecord>>,
) -> Result<(String, Option<i64>)> {
    let detail = serde_json::to_string(error)?;
    if detail.len() > MAX_BYTES {
        let record = Error::from_kind(Kind::ResourceExhausted)
            .context("failure record too large")
            .to_record();
        let detail = serde_json::to_string(&record)?;
        *replacement = Some(record.into());

        return Ok((detail, None));
    }

    let retry = match outcome {
        Outcome::Retry { delay, .. } if attempt < i64::from(u32::MAX) => Some(after(now, *delay)),
        _ => None,
    };

    Ok((detail, retry))
}
