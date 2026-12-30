//! A caller can withdraw a queued operation until the writer takes it.

use std::{borrow::Borrow, future::pending, sync::Arc};

use tokio::time::sleep_until;

use super::{
    access::Access,
    gate::{Gate, timed_out},
    journal::Journal,
    request::{Policy, Request},
};
use crate::{Error, Result, journal::Call, store::LOCK_WAIT};

struct Waiting(Arc<Gate>);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.take();
    }
}

impl Access<'_> {
    pub async fn send<A: ?Sized + 'static, O: Send + 'static, T: Send + 'static>(
        self,
        call: Option<Call>,
        input: impl Borrow<A> + Send + 'static,
        operation: fn(&Journal, &A) -> Result<O>,
        bytes: usize,
        wrap: impl FnOnce(&A, O) -> T + Send + 'static,
    ) -> Result<T> {
        let until = self.started + LOCK_WAIT;
        let timer = sleep_until(until);
        let waiting = Waiting(Gate::new(until, call));
        let mut reply = Request::send(
            self.tx.clone(),
            input,
            operation,
            bytes,
            Policy::New(waiting.0.clone()),
            wrap,
        );

        let expired = async {
            match &waiting.0.call {
                Some(call) => call.expired().await,
                None => pending().await,
            }
        };

        let lost = |_| Error::msg("journal writer stopped before confirming the operation");
        let error = tokio::select! {
            biased;
            result = &mut reply => return result.map_err(lost)?,
            error = expired => error,
            () = timer => timed_out(),
        };

        if waiting.0.take() {
            return Err(error);
        }

        // Once the writer starts, the caller needs a definite outcome.
        reply.await.map_err(lost)?
    }
}
