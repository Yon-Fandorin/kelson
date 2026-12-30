//! Reports the stored delivery status and records its history and diagnostics.

use std::slice;

use tracing::warn;

use super::{results::Sent, schedule::Schedule, settings::Settings};
use crate::{
    Delivery, Queue, Result, Retry, Status,
    delivery::{DEAD, logged_group},
    history,
    store::{Commit, Store},
};

const FAILURE_WARNING_ATTEMPT: u32 = 10;

pub fn stored(
    worker: &Settings,
    sent: Sent<impl Store>,
    commit: Commit,
    state: &mut Schedule<'_, impl Store>,
) -> Result<()> {
    let Commit::Stored {
        status,
        blocks_key,
        replacement,
        outputs,
    } = commit
    else {
        return Ok(());
    };

    let mut delivery = sent.delivery;
    tracing::trace!(
        target: "kelson_message::worker::results",
        id = %delivery.meta.id, outputs = outputs.len(), "committed delivery"
    );
    delivery.status = status;
    if status == Status::Succeeded && !sent.outputs.is_empty() {
        worker.dispatch.memory.enqueue(sent.outputs)?;
    }

    if let Some(error) = replacement {
        delivery.error = Some(error);
        delivery.retry = Some(Retry::Never);
        delivery.delay = None;
    }

    if matches!(status, Status::Cancelled | Status::Expired) {
        delivery.error = None;
        delivery.retry = None;
        delivery.delay = None;
    }

    if delivery.error.is_some() && delivery.meta.attempt == FAILURE_WARNING_ATTEMPT {
        warn!(
            target: "kelson_message::worker::results",
            id = %delivery.meta.id, group = %delivery.group, "message failed ten times"
        );
    }

    if status == Status::Dead {
        dead(&delivery, blocks_key);
    }

    history::record_attempts(&worker.dispatch.history, slice::from_ref(&delivery));
    if let Some(report) = &mut state.report {
        report.push(delivery);
    }

    Ok(())
}

fn dead(delivery: &Delivery, blocked: bool) {
    let error = delivery.error.as_deref();
    let queue = match delivery.queue {
        Queue::Memory => "memory",
        Queue::Journal => "journal",
    };

    let cause = error
        .and_then(|e| e.args.get("kelson_cause"))
        .and_then(|v| v.as_str())
        .filter(|v| *v == "handler_panicked");
    warn!(name: DEAD, target: "kelson::message", event_name = DEAD, queue,
        group = logged_group(&delivery.group), seq = delivery.meta.seq,
        id = %delivery.meta.id, topic = delivery.meta.topic, version = delivery.meta.version,
        attempt = delivery.meta.attempt, kind = error.map(|e| e.kind.as_str()),
        code = error.map(|e| e.code.as_str()), cause, blocked, "a queued delivery is now dead");
}
