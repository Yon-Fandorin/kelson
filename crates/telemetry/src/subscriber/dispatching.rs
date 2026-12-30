//! Tells whether this thread is inside the subscriber, or too close to its end to enter it.

use std::cell::Cell;

#[cfg(feature = "otlp")]
use opentelemetry::Context;

// Debug and Display implementations can themselves emit events while a
// layer is consuming the filter decisions.
thread_local! {
    static DISPATCHING: Cell<bool> = const { Cell::new(false) };
    // The SDK context and the formatter buffer are initialized separately.
    // Register a destructor after each so later destructors cannot log
    // through a layer that has already lost its thread-local state.
    #[cfg(feature = "otlp")]
    static AFTER_CONTEXT: StopDispatch = {
        // A thread can enter a span created elsewhere, even a filtered one.
        // Initialize the SDK context before registering its teardown guard.
        Context::is_current_telemetry_suppressed();

        StopDispatch
    };

    static AFTER_FORMAT: StopDispatch = const { StopDispatch };
}

// Restore the previous dispatch state even if a formatter unwinds.
pub struct DispatchGuard(bool);

struct StopDispatch;

pub fn is_dispatching() -> bool {
    DISPATCHING.get()
}

#[cfg(feature = "otlp")]
pub fn after_context() {
    AFTER_CONTEXT.with(|_| ());
}

pub fn after_format() {
    AFTER_FORMAT.with(|_| ());
}

impl DispatchGuard {
    pub fn enter() -> Self {
        Self(DISPATCHING.replace(true))
    }
}

impl Drop for DispatchGuard {
    fn drop(&mut self) {
        DISPATCHING.set(self.0);
    }
}

impl Drop for StopDispatch {
    fn drop(&mut self) {
        DISPATCHING.set(true);
    }
}
