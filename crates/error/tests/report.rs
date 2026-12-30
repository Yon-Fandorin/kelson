//! The event `Error::report` logs.

use std::{
    error::Error as StdError,
    fmt,
    sync::{Arc, Mutex, PoisonError},
};

use kelson_error::{Error, Kind, RenderContext, Renderer};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span,
    subscriber::with_default,
};

// The limit and the mark of `Error::report`.
const MAX_MESSAGE: usize = 8 * 1024;

const TRUNCATED: &str = " (truncated)";

// Collects the message and level of every event.
#[derive(Default)]
struct Events(Mutex<Vec<(String, Level)>>);

struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl Subscriber for Events {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut message = Message(String::new());
        event.record(&mut message);
        let reported = (message.0, *event.metadata().level());
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(reported);
    }

    fn enter(&self, _: &span::Id) {}

    fn exit(&self, _: &span::Id) {}
}

// Reports `error` once and returns the message and level of the event.
fn reported_event(error: &Error) -> (String, Level) {
    let rendered = Renderer::new().render(error, &RenderContext::new());
    let collector = Arc::new(Events::default());
    with_default(Arc::clone(&collector), || error.report("test", &rendered));

    let mut events = collector.0.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(events.len(), 1, "{events:?}");
    let (message, level) = events.remove(0);
    // A missing message would read as an empty one.
    assert!(!message.is_empty(), "the event has no message");

    (message, level)
}

fn reported(error: &Error) -> String {
    let (message, _) = reported_event(error);

    message
}

// A Link can have another Link as its cause.
#[derive(Debug)]
struct Link {
    text: &'static str,
    source: Option<Box<Link>>,
}

impl fmt::Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.text)
    }
}

impl StdError for Link {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn StdError + 'static))
    }
}

#[test]
fn a_report_within_the_limit_keeps_the_whole_text() {
    let error = Error::msg("cause").context("outer");
    assert_eq!(reported(&error), "outer: cause");

    let full = "x".repeat(MAX_MESSAGE);
    assert_eq!(reported(&Error::msg(&full)), full);
}

#[test]
fn each_kind_is_reported_at_the_expected_level() {
    for kind in Kind::ALL.iter().copied() {
        let expected = match kind {
            Kind::Internal => Level::ERROR,
            Kind::Unimplemented | Kind::Unavailable | Kind::DeadlineExceeded => Level::WARN,
            _ => Level::DEBUG,
        };

        let (_, level) = reported_event(&Error::from_kind(kind));
        assert_eq!(level, expected, "{kind:?}");
    }
}

#[test]
fn a_report_keeps_every_cause_of_a_nested_chain() {
    let bottom = Link {
        text: "bottom",
        source: None,
    };
    let middle = Link {
        text: "middle",
        source: Some(Box::new(bottom)),
    };
    let top = Link {
        text: "top",
        source: Some(Box::new(middle)),
    };
    let error = Error::from(top).context("context");
    assert_eq!(reported(&error), "context: top: middle: bottom");
}

#[test]
fn a_longer_report_is_cut_and_marked() {
    let long = "x".repeat(MAX_MESSAGE + 1);
    let message = reported(&Error::msg(&long));
    assert_eq!(message, format!("{}{TRUNCATED}", &long[..MAX_MESSAGE]));

    // A long chain is cut the same way, across its parts.
    let mut error = Error::msg("cause");
    for _ in 0..MAX_MESSAGE {
        error = error.context("context");
    }

    let message = reported(&error);
    assert_eq!(message.len(), MAX_MESSAGE + TRUNCATED.len());
    assert!(message.starts_with("context: context: "));
    assert!(message.ends_with(TRUNCATED));
}

#[test]
fn a_cut_never_splits_a_character() {
    // Each character takes three bytes, so the 8 KiB limit falls inside a character.
    // The report cuts the text at the preceding character boundary.
    let long = "가".repeat(MAX_MESSAGE);
    let message = reported(&Error::msg(&long));
    let kept = MAX_MESSAGE - MAX_MESSAGE % 3;
    assert_eq!(message, format!("{}{TRUNCATED}", &long[..kept]));
}
