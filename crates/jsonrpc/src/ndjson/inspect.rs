//! Defines the callback that inspects a line before decoding or writing it.

use std::panic::AssertUnwindSafe;

// The wrapper keeps the reader and writer unwind safe. If the callback panics, the writer
// closes and the caller must discard the reader.
pub type LineInspector = AssertUnwindSafe<Box<dyn FnMut(&[u8]) + Send + Sync>>;
