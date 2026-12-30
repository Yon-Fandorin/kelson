use std::{
    collections::BTreeMap,
    convert::Infallible,
    fmt, mem,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use axum::body::Body;
use futures_util::stream;
use tracing::field;

pub struct Fields<'a>(pub &'a mut BTreeMap<&'static str, String>);

impl field::Visit for Fields<'_> {
    fn record_str(&mut self, field: &field::Field, value: &str) {
        self.0.insert(field.name(), value.to_owned());
    }

    fn record_debug(&mut self, field: &field::Field, value: &dyn fmt::Debug) {
        self.0.insert(field.name(), format!("{value:?}"));
    }
}

// Read and drop counts for two-byte response bodies.
#[derive(Default)]
pub struct BodyUse {
    reads: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}

impl BodyUse {
    pub fn body(&self) -> Body {
        let reads = Arc::clone(&self.reads);
        let unread = PanicOnDrop(Arc::clone(&self.drops));

        Body::from_stream(stream::once(async move {
            reads.fetch_add(1, Ordering::Relaxed);
            mem::forget(unread);

            Ok::<_, Infallible>("ok")
        }))
    }

    pub fn assert_dropped_unread(&self) {
        assert_eq!(self.reads.load(Ordering::Relaxed), 0);
        assert_eq!(self.drops.load(Ordering::Relaxed), 1);
    }
}

struct PanicOnDrop(Arc<AtomicUsize>);

impl Drop for PanicOnDrop {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
        panic!("unread body dropped");
    }
}
