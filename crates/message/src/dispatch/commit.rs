//! Submits an outbox to the store before releasing its volatile commands to memory.

use std::{num::NonZeroU64, sync::Arc, time::Instant};

use tokio_util::sync::CancellationToken;

use super::{scope::Output, state::Dispatch};
#[cfg(any(feature = "sqlite", feature = "postgres"))]
use crate::journal::Call;
use crate::{
    Error, Kind, Result, lifecycle,
    store::{Accepted, Store, SubmissionKey, Submit},
};

impl Dispatch {
    pub async fn commit(
        &self,
        output: Output,
        max_outstanding: Option<NonZeroU64>,
        once: Option<SubmissionKey>,
        permit: Option<Arc<lifecycle::Permit>>,
        _request: Option<(Instant, CancellationToken)>,
    ) -> Result<Accepted> {
        if max_outstanding.is_some() && (!self.has_journal() || !output.after_commit.is_empty()) {
            return Err(Error::from_kind(Kind::FailedPrecondition)
                .context("the limit requires a journal command"));
        }

        let _started = self.start().await?;
        if output.staged.is_empty() && max_outstanding.is_none() {
            return if output.after_commit.is_empty() {
                Ok(Accepted::Inserted(Vec::new()))
            } else {
                self.memory
                    .enqueue(output.after_commit)
                    .map(Accepted::Inserted)
            };
        }

        let batch = Submit::New {
            messages: output.staged,
            once,
            max_outstanding,
        };

        #[cfg(any(feature = "sqlite", feature = "postgres"))]
        if let Some(store) = &self.journal {
            let call = _request.map(|(deadline, cancel)| Call {
                clock: self.clock.clone(),
                service: self.lifecycle.clone(),
                deadline,
                cancel,
            });
            let memory = self.memory.clone();

            return store
                .access(_started)
                .submit(call, batch, move || {
                    let _permit = permit;
                    if !output.after_commit.is_empty() {
                        memory.enqueue(output.after_commit)?;
                    }

                    Ok(())
                })
                .await;
        }

        let result = self.memory.submit(batch).await;
        drop(permit);

        result
    }
}
