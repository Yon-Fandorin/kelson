use std::{fmt, panic};

struct PanickingField;

impl fmt::Debug for PanickingField {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
        panic!("formatting failed");
    }
}

// Panics while a layer formats a DEBUG event, which standard error does not receive, then logs a
// warning on the same thread.
pub fn panic_midway_through_a_debug_event() {
    panic::set_hook(Box::new(|_| {}));
    let failed = panic::catch_unwind(|| {
        tracing::debug!(target: "shop", card = "4111", bad = ?PanickingField, "debug only");
    });
    // The default hook reports a failed assertion below.
    drop(panic::take_hook());
    assert!(failed.is_err());
    tracing::warn!(target: "shop", "careful");
}
