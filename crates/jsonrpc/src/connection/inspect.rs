//! Shares one callback between the two directions of an NDJSON connection.

use std::{
    fmt,
    panic::{RefUnwindSafe, UnwindSafe},
    sync::Arc,
};

use crate::Line;

type LineCallback = dyn Fn(Line<'_>) + Send + Sync;

#[derive(Clone, Default)]
pub struct LineInspector(pub Option<Arc<LineCallback>>);

// The builder stays unwind safe, since a panic in the callback ends the connection.
impl UnwindSafe for LineInspector {}
impl RefUnwindSafe for LineInspector {}

impl fmt::Debug for LineInspector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.is_some().fmt(f)
    }
}
