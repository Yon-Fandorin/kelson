use std::{
    any::Any,
    mem,
    panic::{AssertUnwindSafe, catch_unwind},
};

use kelson_error::{Error, Kind};

// A caught panic payload is an application value whose destructor can panic
// again. Keep it until the fallback result is built, and then drop it with
// `dispose`, also while a panic from building that result unwinds.
pub struct Caught(Option<Box<dyn Any + Send>>);

impl Caught {
    pub fn new(payload: Box<dyn Any + Send>) -> Self {
        Self(Some(payload))
    }
}

impl Drop for Caught {
    fn drop(&mut self) {
        if let Some(payload) = self.0.take() {
            dispose(payload);
        }
    }
}

// Returns the error that answers a request whose handling panicked, and drops the payload
// of the panic.
pub fn internal(payload: Box<dyn Any + Send>) -> Error {
    let _payload = Caught::new(payload);

    Error::from_kind(Kind::Internal)
}

// Drops a value whose destructor can run application code. A panic payload
// can hold resources, so drop it too. If that drop also panics, leak only
// the second payload.
fn dispose<T>(value: T) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(move || drop(value)))
        && let Err(second) = catch_unwind(AssertUnwindSafe(move || drop(payload)))
    {
        mem::forget(second);
    }
}
