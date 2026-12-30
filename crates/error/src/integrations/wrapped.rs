//! The sqlx and validator integrations use these helpers to inspect wrapped errors.

use std::{error::Error as StdError, io, sync::Arc};

// I/O errors display the inner error but skip it in source(). Inspect the
// value they display before deciding whether a log message needs a summary.
pub fn unwrap_io<'a>(mut error: &'a (dyn StdError + 'static)) -> &'a (dyn StdError + 'static) {
    while let Some(inner) = downcast::<io::Error>(error).and_then(io::Error::get_ref) {
        error = inner;
    }

    error
}

// Box and Arc forward source() to the inner error, skipping the error itself.
pub fn downcast<'a, T: StdError + 'static>(source: &'a (dyn StdError + 'static)) -> Option<&'a T> {
    source
        .downcast_ref::<T>()
        .or_else(|| source.downcast_ref::<Box<T>>().map(Box::as_ref))
        .or_else(|| source.downcast_ref::<Arc<T>>().map(Arc::as_ref))
        .or_else(|| {
            source
                .downcast_ref::<Arc<dyn StdError + Send + Sync>>()?
                .as_ref()
                .downcast_ref()
        })
}
