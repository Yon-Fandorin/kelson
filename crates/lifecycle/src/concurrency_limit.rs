//! Admission to a shared concurrency limit.

use std::{num::NonZeroUsize, sync::Arc};

use tokio::sync::{Semaphore, TryAcquireError};

use crate::{AdmitError, LimitedPermit, limited_permit, state::State};

/// A limit on concurrent work shared by all clones.
///
/// Each call to [`Handle::limited`](crate::Handle::limited) creates an independent limit.
/// All limits on the same [`Lifecycle`](crate::Lifecycle) share its shutdown and drain.
#[derive(Clone, Debug)]
pub struct ConcurrencyLimit {
    state: State,
    slots: Arc<Semaphore>,
}

// Each limit has its own semaphore and shares the service's drain.
pub fn create_limit(state: State, max: NonZeroUsize) -> ConcurrencyLimit {
    // Tokio panics above its own maximum, which is more work than can run at once.
    let slots = max.get().min(Semaphore::MAX_PERMITS);

    ConcurrencyLimit {
        state,
        slots: Arc::new(Semaphore::new(slots)),
    }
}

impl ConcurrencyLimit {
    /// Waits for a slot and registers the work with the service.
    ///
    /// Waiters get slots in queue order. Only admitted work counts toward
    /// [`Drain::wait`](crate::Drain::wait). Dropping the future gives up its place
    /// in the queue and releases any reserved slot.
    ///
    /// ```
    /// # use kelson_lifecycle::ConcurrencyLimit;
    /// # async fn export(limit: &ConcurrencyLimit) -> Result<(), Box<dyn std::error::Error>> {
    /// use std::time::Duration;
    ///
    /// let permit = tokio::time::timeout(Duration::from_secs(2), limit.admit()).await??;
    /// # drop(permit);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns only [`AdmitError::Inactive`], immediately during startup or as soon
    /// as admission closes, even if every slot is in use.
    pub async fn admit(&self) -> Result<LimitedPermit, AdmitError> {
        match self.try_admit() {
            Err(AdmitError::AtCapacity) => {},
            result => return result,
        }

        let slot = tokio::select! {
            biased;
            () = self.state.closed() => return Err(AdmitError::Inactive),
            slot = self.slots.clone().acquire_owned() => slot.map_err(|_| AdmitError::Inactive)?,
        };

        // Admission can close between receiving the slot and registering the work.
        let (permit, ()) = self.state.admit(|| Ok(()))?;

        Ok(limited_permit::issue(slot, permit))
    }

    /// Tries to reserve one slot and register the work with the service.
    ///
    /// Never waits for capacity. Only successful calls count toward
    /// [`Drain::wait`](crate::Drain::wait).
    ///
    /// # Errors
    ///
    /// Returns [`AdmitError::Inactive`] during startup or after admission closes,
    /// even if every slot is in use. Returns [`AdmitError::AtCapacity`] when no slot
    /// is available while the service is ready or in its shutdown delay.
    pub fn try_admit(&self) -> Result<LimitedPermit, AdmitError> {
        let (permit, slot) = self.state.admit(|| {
            self.slots
                .clone()
                .try_acquire_owned()
                .map_err(|error| match error {
                    TryAcquireError::Closed => AdmitError::Inactive,
                    TryAcquireError::NoPermits => AdmitError::AtCapacity,
                })
        })?;

        Ok(limited_permit::issue(slot, permit))
    }
}

#[cfg(test)]
mod tests;
