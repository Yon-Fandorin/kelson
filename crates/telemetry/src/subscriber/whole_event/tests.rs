use std::{
    error::Error,
    fmt, io, mem,
    sync::{Arc, Mutex},
};

use tracing::{Event, Subscriber, field, subscriber};
use tracing_subscriber::{
    Layer, Registry,
    fmt::{FmtContext, FormatEvent, FormatFields, MakeWriter, format::Writer, layer},
    layer::SubscriberExt,
    registry::LookupSpan,
};

use super::{RETAINED_CAPACITY, SPARE, WholeEvent};

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn writer(&self) -> impl for<'a> MakeWriter<'a> + use<> {
        let captured = self.clone();

        move || captured.clone()
    }

    fn output(&self) -> impl Fn(&[u8]) + use<> {
        let captured = self.clone();

        move |bytes| captured.0.lock().unwrap().extend_from_slice(bytes)
    }

    fn take(&self) -> String {
        String::from_utf8(mem::take(&mut self.0.lock().unwrap())).unwrap()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);

        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// A formatter that writes part of an event and then fails.
struct FailsMidway;

impl<S, N> FormatEvent<S, N> for FailsMidway
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        _: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        _: &Event<'_>,
    ) -> fmt::Result {
        writer.write_str("half an event")?;

        Err(fmt::Error)
    }
}

#[test]
fn events_read_the_same_as_without_the_wrapper() {
    let captured = Captured::default();
    let output = || {
        layer()
            .with_writer(captured.writer())
            .with_ansi(false)
            .without_time()
    };

    // As installed, the wrapper writes each event and the layer's own writer discards its input.
    let wrapped = || {
        layer()
            .with_writer(io::sink)
            .with_ansi(false)
            .without_time()
    };

    let render = |layer: Box<dyn Layer<Registry> + Send + Sync>| {
        subscriber::with_default(Registry::default().with(layer), emit);

        captured.take()
    };

    let pretty = render(output().pretty().boxed());
    assert!(pretty.contains("explicit parent"), "{pretty}");
    let whole = wrapped().pretty().map_event_format(|format| WholeEvent {
        format,
        output: captured.output(),
    });
    assert_eq!(render(whole.boxed()), pretty);

    let json = render(output().json().boxed());
    assert!(json.contains("explicit parent"), "{json}");
    let whole = wrapped().json().map_event_format(|format| WholeEvent {
        format,
        output: captured.output(),
    });
    assert_eq!(render(whole.boxed()), json);
}

#[test]
fn a_thread_reuses_its_buffer_but_releases_an_oversized_one() {
    let captured = Captured::default();
    let output = layer()
        .with_writer(io::sink)
        .map_event_format(|format| WholeEvent {
            format,
            output: captured.output(),
        });

    subscriber::with_default(Registry::default().with(output), || {
        // A new buffer for the small event would not reach this capacity.
        SPARE.set(String::with_capacity(RETAINED_CAPACITY));
        tracing::info!("small");
        let kept = SPARE.take();
        assert!(kept.capacity() >= RETAINED_CAPACITY, "{}", kept.capacity());
        SPARE.set(kept);

        let payload = "x".repeat(4 * RETAINED_CAPACITY);
        tracing::info!(payload, "large");
        let kept = SPARE.take().capacity();
        assert!(kept <= RETAINED_CAPACITY, "{kept}");
    });

    let text = captured.take();
    assert!(text.len() > 4 * RETAINED_CAPACITY, "{}", text.len());
}

#[test]
fn an_event_that_fails_to_format_is_not_written() {
    let captured = Captured::default();
    let output = layer()
        .with_writer(io::sink)
        .map_event_format(|_| WholeEvent {
            format: FailsMidway,
            output: captured.output(),
        });

    subscriber::with_default(Registry::default().with(output), || {
        tracing::info!("broken");
    });

    assert_eq!(captured.take(), "");
}

// Emits events that reach the span, field and error parts of both formatters.
fn emit() {
    let outer = tracing::info_span!("outer", path = "/a b", count = 2);
    let _outer = outer.enter();
    let inner = tracing::info_span!("inner", late = field::Empty);
    inner.record("late", "filled");
    tracing::info!(
        orders = 3,
        quoted = "say \"hi\"\n\u{1b}[31m",
        "ready\u{1b}[0m"
    );

    tracing::warn!(parent: &inner, "explicit parent");

    let _inner = inner.enter();
    let error = io::Error::other("failed");
    tracing::error!(error = &error as &dyn Error, "stopped");
}
