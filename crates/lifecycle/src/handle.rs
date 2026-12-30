//! Lets workers observe the service and admit work.

use std::num::NonZeroUsize;

use crate::{ConcurrencyLimit, Permit, Phase, concurrency_limit::create_limit, state::State};

/// Shared view of a service and its admission policy.
#[derive(Clone, Debug)]
pub struct Handle {
    state: State,
}

pub fn create_handle(state: State) -> Handle {
    Handle { state }
}

impl Handle {
    /// Returns the current phase. Only [`Phase::Ready`] reports readiness.
    pub fn phase(&self) -> Phase {
        self.state.phase()
    }

    /// Returns the number of permits still held across the service.
    ///
    /// This counts permits just like `in_flight` in
    /// [`DrainOutcome::TimedOut`](crate::DrainOutcome::TimedOut). A request may hold several
    /// permits. Waiting for a slot adds none.
    ///
    /// Use this snapshot for logs and metrics. To decide whether to accept work,
    /// call [`Self::try_admit`] or use a [`ConcurrencyLimit`].
    ///
    /// ```
    /// # let mut service = kelson_lifecycle::Lifecycle::new();
    /// # service.mark_ready();
    /// # let handle = service.handle();
    /// let permit = handle.try_admit().ok_or("service unavailable")?;
    /// assert_eq!(handle.in_flight(), 1);
    /// drop(permit);
    /// assert_eq!(handle.in_flight(), 0);
    /// # Ok::<(), &'static str>(())
    /// ```
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.state.in_flight()
    }

    /// Waits until the service becomes ready, starts shutting down or stops.
    /// Returns at once after startup.
    pub async fn started(&self) {
        self.state.started().await;
    }

    /// Waits until the service starts draining or stops.
    ///
    /// This wakes when [`Shutdown::delay`](crate::Shutdown::delay) starts. [`Self::closed`] waits
    /// for the delay to end. With no delay, both wake when admission closes. Returns immediately in
    /// [`Phase::Draining`] or [`Phase::Stopped`], even if the controller was dropped during
    /// startup.
    ///
    /// A gRPC health reporter can publish a status change as soon as readiness turns off.
    ///
    /// ```
    /// # async fn report(handle: kelson_lifecycle::Handle, publish: impl Fn(&str)) {
    /// handle.draining().await;
    /// publish("NOT_SERVING");
    /// # }
    /// ```
    pub async fn draining(&self) {
        self.state.draining().await;
    }

    /// Waits until admission closes permanently, including on controller drop.
    /// During startup this waits for shutdown, even though work cannot enter yet.
    pub async fn closed(&self) {
        self.state.closed().await;
    }

    /// Waits until the controller stops, including on drop or timeout.
    /// Observing shutdown through a handle does not hold a permit. Workers
    /// that still hold a permit at this point should cancel their work.
    pub async fn stopped(&self) {
        self.state.stopped().await;
    }

    /// Registers one unit of work if admission is open.
    ///
    /// Use this check at the point of admission. A previous [`phase`](Self::phase)
    /// reading may be stale, and the shutdown delay still admits work.
    #[must_use = "dropping the permit removes the work from the drain"]
    pub fn try_admit(&self) -> Option<Permit> {
        self.state.admit(|| Ok(())).ok().map(|(permit, ())| permit)
    }

    /// Creates an independent limit of `max` concurrent units of work.
    ///
    /// You can create a limit in any phase. Creation reserves no permits.
    /// Clone the returned [`ConcurrencyLimit`] to share its capacity across callers.
    /// Work admitted through [`Self::try_admit`] does not count toward this limit.
    /// A `max` above Tokio's `Semaphore::MAX_PERMITS` counts as that maximum.
    ///
    /// ```
    /// use std::num::NonZeroUsize;
    ///
    /// use kelson_lifecycle::{AdmitError, Lifecycle};
    ///
    /// let mut service = Lifecycle::new();
    /// let limit = service.handle().limited(NonZeroUsize::MIN);
    /// let peer = limit.clone();
    /// service.mark_ready();
    ///
    /// let permit = limit.try_admit()?;
    /// assert_eq!(peer.try_admit().unwrap_err(), AdmitError::AtCapacity);
    /// let drain = service.quiesce();
    /// assert_eq!(peer.try_admit().unwrap_err(), AdmitError::Inactive);
    /// drop(permit);
    /// drop(drain);
    ///
    /// # Ok::<(), AdmitError>(())
    /// ```
    pub fn limited(&self, max: NonZeroUsize) -> ConcurrencyLimit {
        create_limit(self.state.clone(), max)
    }
}
