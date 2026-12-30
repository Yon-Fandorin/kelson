use std::{
    mem,
    panic::{self, AssertUnwindSafe},
};

// Drops the value and contains a panic from its destructor.
pub fn discard<T>(value: T) {
    if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(move || drop(value)))
        && let Err(second) = panic::catch_unwind(AssertUnwindSafe(move || drop(payload)))
    {
        // Release resources in the first payload, but stop if its destructor also panics.
        mem::forget(second);
    }
}
