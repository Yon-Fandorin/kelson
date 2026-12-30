use std::{fmt, sync::Arc, time::Duration};

use super::*;

#[test]
fn a_drain_past_its_deadline_logs_the_named_event() {
    use std::sync::Mutex;

    use tracing::{
        Event, Level, Metadata, Subscriber,
        field::{Field, Visit},
        span,
        subscriber::with_default,
    };

    // The subscriber keeps each event's name, target, level and fields.
    // It stores field values as text.
    type Captured = (
        &'static str,
        &'static str,
        Level,
        Vec<(&'static str, String)>,
    );

    struct Fields(Vec<(&'static str, String)>);

    impl Visit for Fields {
        fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
            self.0.push((field.name(), format!("{value:?}")));
        }

        fn record_str(&mut self, field: &Field, value: &str) {
            self.0.push((field.name(), value.to_owned()));
        }

        fn record_u64(&mut self, field: &Field, value: u64) {
            self.0.push((field.name(), format!("int {value}")));
        }
    }

    #[derive(Default)]
    struct Capture(Mutex<Vec<Captured>>);

    impl Subscriber for Capture {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }

        fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

        fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

        fn event(&self, event: &Event<'_>) {
            let metadata = event.metadata();
            let mut fields = Fields(Vec::new());
            event.record(&mut fields);

            self.0.lock().unwrap().push((
                metadata.name(),
                metadata.target(),
                *metadata.level(),
                fields.0,
            ));
        }

        fn enter(&self, _: &span::Id) {}

        fn exit(&self, _: &span::Id) {}
    }

    let shutdown = Shutdown::new(Duration::ZERO, Duration::from_millis(1500));
    // Use two counts so a fixed number cannot pass for the field.
    for in_flight in [1, 7] {
        let capture = Arc::new(Capture::default());
        let result = with_default(Arc::clone(&capture), || {
            drain_result(Ok(DrainOutcome::TimedOut { in_flight }), shutdown)
        });

        assert!(matches!(result, Err(RunError::TimedOut)));
        let events = capture.0.lock().unwrap();
        assert_eq!(
            *events,
            [(
                "kelson.shutdown.deadline_elapsed",
                "kelson::app",
                Level::ERROR,
                vec![
                    (
                        "message",
                        "shutdown deadline elapsed; work still running is cut off".to_owned()
                    ),
                    ("event_name", "kelson.shutdown.deadline_elapsed".to_owned()),
                    ("timeout_ms", "int 1500".to_owned()),
                    ("in_flight", format!("int {in_flight}")),
                ],
            )]
        );
    }

    // A full drain and a clock error log nothing, at any level.
    let capture = Arc::new(Capture::default());
    let (drained, failed) = with_default(Arc::clone(&capture), || {
        (
            drain_result(Ok(DrainOutcome::Drained), shutdown),
            drain_result(Err(TimeOverflow), shutdown),
        )
    });
    assert!(drained.is_ok());
    assert!(matches!(failed, Err(RunError::Clock(TimeOverflow))));
    assert!(capture.0.lock().unwrap().is_empty());
}
