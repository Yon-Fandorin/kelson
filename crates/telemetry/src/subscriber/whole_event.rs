use std::{cell::Cell, fmt};

use tracing_core::{Event, Subscriber};
use tracing_subscriber::{
    fmt::{FmtContext, FormatEvent, FormatFields, format::Writer},
    registry::LookupSpan,
};

// Most capacity that a thread keeps for its next event.
const RETAINED_CAPACITY: usize = 16 * 1024;

thread_local! {
    static SPARE: Cell<String> = const { Cell::new(String::new()) };
}

// The fmt layers on a thread share one buffer, and a layer clears it only after its formatter
// returns. A field that panics leaves half an event there, which the next fmt layer to run on the
// thread writes out. This formatter therefore writes into a buffer of its own and sends the
// finished event to `output` itself. The layer that runs it must discard what its own writer
// receives.
pub struct WholeEvent<F, W> {
    pub format: F,
    pub output: W,
}

impl<S, N, F, W> FormatEvent<S, N> for WholeEvent<F, W>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
    F: FormatEvent<S, N>,
    W: Fn(&[u8]),
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        _: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        // A panic drops the taken buffer together with what was written to it.
        let mut buffer = SPARE.try_with(Cell::take).unwrap_or_default();
        // `Writer::new` matches the layer's settings: no ANSI colors, and escapes sanitized.
        let result = self
            .format
            .format_event(ctx, Writer::new(&mut buffer), event);
        if result.is_ok() && !buffer.is_empty() {
            (self.output)(buffer.as_bytes());
        }

        buffer.clear();
        buffer.shrink_to(RETAINED_CAPACITY);
        let _ = SPARE.try_with(|spare| spare.set(buffer));

        result
    }
}

#[cfg(test)]
mod tests;
