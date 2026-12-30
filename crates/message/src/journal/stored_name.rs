//! Maps message kinds and delivery states to the names stored in both journals.

use crate::{Error, Kind, MessageKind, Result, Status};

pub fn stored_kind(kind: MessageKind) -> Result<&'static str> {
    match kind {
        MessageKind::Event => Ok("event"),
        MessageKind::Command => Ok("command"),
        MessageKind::Request => Err(Error::from_kind(Kind::FailedPrecondition)
            .context("requests have no journal subscriptions")),
    }
}

pub fn message_kind(name: &str) -> Result<MessageKind> {
    match name {
        "event" => Ok(MessageKind::Event),
        "command" => Ok(MessageKind::Command),
        _ => Err(Error::msg("unknown journal message kind")),
    }
}

pub fn state_name(status: Status) -> &'static str {
    match status {
        Status::Pending => "pending",
        Status::Running => "running",
        Status::Succeeded => "done",
        Status::Failed => "failed",
        Status::Snoozed => "snoozed",
        Status::Dead => "dead",
        Status::Expired => "expired",
        Status::Cancelled => "cancelled",
    }
}

pub fn delivery_status(state: &str, running: bool) -> Option<Status> {
    Some(match state {
        _ if running => Status::Running,
        "pending" => Status::Pending,
        "done" => Status::Succeeded,
        "failed" => Status::Failed,
        "snoozed" => Status::Snoozed,
        "blocked" | "dead" => Status::Dead,
        "expired" => Status::Expired,
        "cancelled" | "discarded" => Status::Cancelled,
        _ => return None,
    })
}
