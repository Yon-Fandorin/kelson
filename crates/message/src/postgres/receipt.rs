//! Returns leases when a claim arrives late or its caller drops the reply.

use std::sync::{Arc, PoisonError};

use tokio::time::Instant;

use super::{
    attached::Attached,
    claim,
    lease::{Active, TTL},
    recover,
    write::Policy,
};
use crate::{
    Result,
    store::{Batch, LeaseSignals, Slots, Store},
};

// A detached task may finish just before or just after its caller drops the reply.
pub struct Receipt {
    pub worker: Attached,
    pub batch: Batch,
}

impl Attached {
    pub async fn receive(&self, slots: Vec<Slots>, total: usize) -> Result<Receipt> {
        self.returns();
        self.flush().await?;
        let position = &self.shared.after;
        let cursor = || position.lock().unwrap_or_else(PoisonError::into_inner);
        let scan = (slots, total, *cursor());
        let (start, recovered, claimed, unreadable) = self
            .shared
            .write(
                || self.store.worker(),
                Policy::Worker(None),
                &scan,
                async |db, (slots, total, after)| {
                    let recovered = recover::recover(db, slots, *after).await?;
                    let start = Instant::now();
                    let (claimed, unreadable) = claim::take(db, slots, *total).await?;

                    Ok((start, recovered, claimed, unreadable))
                },
            )
            .await?;

        for failure in recovered.unreadable.into_iter().chain(unreadable) {
            failure.warn();
        }

        *cursor() = recovered.next.unwrap_or_default();
        if recovered.next.is_some() {
            self.changed().notify_one();
        }

        let mut receipt = Receipt {
            worker: self.clone(),
            batch: Batch {
                claimed,
                expired: recovered.expired,
            },
        };

        receipt.track(start);

        Ok(receipt)
    }
}

impl Receipt {
    pub fn track(&mut self, start: Instant) {
        if start.elapsed() >= TTL {
            // Confirmation may have taken longer than the lease itself.
            self.release();
        } else {
            let until = start + TTL;
            let mut held = self.worker.shared.held();
            for claim in &mut self.batch.claimed {
                let signals = Arc::new(LeaseSignals::default());
                claim.signals = Some(signals.clone());
                held.insert(claim.lease.clone(), Active { signals, until });
            }
        }
    }

    fn release(&mut self) {
        for claim in self.batch.claimed.drain(..) {
            self.worker.release(claim.lease);
        }
    }
}

impl Drop for Receipt {
    fn drop(&mut self) {
        self.release();
    }
}
