//! Returns claimed leases if the caller drops the reply before taking the batch.

use std::{mem, sync::mpsc::Sender};

use super::{
    journal::Journal,
    request::{Policy, Request},
};
use crate::{
    Result,
    store::{Batch, Lease, Slots},
};

// A caller can disappear even after the writer has sent its reply.
struct Receipt {
    tx: Sender<Request>,
    batch: Batch,
}

impl Drop for Receipt {
    fn drop(&mut self) {
        for claim in self.batch.claimed.drain(..) {
            release(self.tx.clone(), claim.lease);
        }
    }
}

pub async fn claim(tx: Sender<Request>, slots: Vec<Slots>, total: usize) -> Result<Batch> {
    // An unreceived claim must still be able to return its leases during close.
    let mut receipt = Request::send(
        tx.clone(),
        (slots, total),
        Journal::claim,
        0,
        Policy::Wait,
        move |_, (batch, unreadable)| {
            for failure in unreadable {
                failure.warn();
            }

            Receipt { tx, batch }
        },
    )
    .await??;

    Ok(mem::take(&mut receipt.batch))
}

pub fn release(tx: Sender<Request>, lease: Lease) {
    drop(Request::send(
        tx,
        lease,
        Journal::release,
        0,
        Policy::Wait,
        |_, value| value,
    ));
}
