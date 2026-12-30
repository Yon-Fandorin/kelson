use std::{
    mem,
    panic::{self, AssertUnwindSafe},
};

// Both the rejected value and any panic payload can have application-defined destructors.
// If both panic, leak only the second payload to preserve the decoding error.
pub fn discard<T>(value: T) {
    if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(move || drop(value)))
        && let Err(second) = panic::catch_unwind(AssertUnwindSafe(move || drop(payload)))
    {
        mem::forget(second);
    }
}
