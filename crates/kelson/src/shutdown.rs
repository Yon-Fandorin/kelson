//! Records the first shutdown request.

use std::{
    fmt,
    time::{Duration, Instant},
};

use kelson_lifecycle::{Clock, Lifecycle, Permit, SystemClock};
use tokio::{runtime::Handle, sync::watch};

/// A cloneable handle that requests shutdown of one application.
///
/// Dropping a handle has no effect. Await the application's run future to
/// observe the outcome of shutdown. Debug formatting takes a snapshot of
/// [`requested_at`](Self::requested_at) before calling the writer.
#[derive(Clone)]
pub struct ShutdownHandle(watch::Sender<Record>);

#[derive(Default)]
struct Record {
    requested_at: Option<Instant>,
    finished: bool,
}

impl ShutdownHandle {
    /// Records the first request and notifies the supervisor synchronously.
    ///
    /// Admission may still be open when this returns. Repeated requests and
    /// requests after the application finishes or is discarded have no effect.
    ///
    /// The first request reads the calling thread's Tokio clock. It uses real
    /// time outside a runtime or after Tokio's thread-local context has been
    /// destroyed. If the app uses paused time, call
    /// [`Handle::enter`](tokio::runtime::Handle::enter) on the app's runtime
    /// handle and keep the guard alive while requesting shutdown from another thread.
    pub fn request_shutdown(&self) {
        self.0.send_if_modified(|record| {
            if record.finished || record.requested_at.is_some() {
                return false;
            }

            // Tokio's test clock can panic during thread-local destruction.
            let now = match Handle::try_current() {
                Err(error) if error.is_thread_local_destroyed() => Instant::now(),
                _ => SystemClock.now(),
            };
            record.requested_at = Some(now);

            true
        });
    }

    /// Returns the monotonic timestamp recorded by the first shutdown request.
    ///
    /// All handles see `None` until a request, signal, caller cancellation or
    /// task exit starts shutdown. The timestamp remains available after the run.
    ///
    /// The timestamp comes from the thread that recorded the request. With
    /// paused time, use [`Handle::enter`](tokio::runtime::Handle::enter) on
    /// external threads so the request and deadline calculations share the
    /// app's clock.
    pub fn requested_at(&self) -> Option<Instant> {
        self.0.borrow().requested_at
    }
}

impl fmt::Debug for ShutdownHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let requested_at = self.requested_at();

        f.debug_struct("ShutdownHandle")
            .field("requested_at", &requested_at)
            .finish_non_exhaustive()
    }
}

// The app transfers this owner to its supervisor on the first poll.
pub struct Control {
    pub handle: ShutdownHandle,
    pub total: Option<Duration>,
    #[cfg(test)]
    pub request_on_open: bool,
    #[cfg(test)]
    pub after_flush: Option<fn()>,
}

impl Control {
    pub fn new() -> Self {
        Self {
            handle: ShutdownHandle(watch::Sender::new(Record::default())),
            total: None,
            #[cfg(test)]
            request_on_open: false,
            #[cfg(test)]
            after_flush: None,
        }
    }

    pub async fn requested(&self) {
        let mut receiver = self.handle.0.subscribe();
        let _ = receiver
            .wait_for(|record| record.requested_at.is_some())
            .await;
    }

    pub fn open(&self, lifecycle: &mut Lifecycle) -> Option<Permit> {
        #[cfg(test)]
        if self.request_on_open {
            self.handle.request_shutdown();
        }

        // The read decides whether to open. Release the guard before waking
        // observers, which can synchronously request shutdown.
        if self.handle.requested_at().is_some() {
            return None;
        }

        lifecycle.mark_ready();

        // Only the owner of the lifecycle can close admission, and this call borrows it, so the
        // permit is always available here. `None` from `open` means that a request came first.
        lifecycle.handle().try_admit()
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.handle.0.send_modify(|record| record.finished = true);
    }
}

#[cfg(test)]
mod tests;
