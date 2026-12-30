//! An application layer that writes each callback it receives to `<name>.log`.

use std::{
    fmt, fs,
    io::Write,
    sync::{Mutex, PoisonError},
};

use kelson_telemetry::tracing_subscriber::{Layer, Registry, layer::Context};
use tracing::{
    Dispatch, Event, Metadata,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};

pub struct Recorder {
    file: Mutex<fs::File>,
    skipped: &'static str,
    dropped: &'static str,
    panics_on: &'static str,
    echoes: bool,
}

#[derive(Default)]
struct Message(String);

impl Recorder {
    pub fn create(name: &str) -> Self {
        Self {
            file: Mutex::new(fs::File::create(format!("{name}.log")).unwrap()),
            skipped: "",
            dropped: "",
            panics_on: "",
            echoes: false,
        }
    }

    // `enabled` rejects this target.
    pub fn skipping(mut self, target: &'static str) -> Self {
        self.skipped = target;

        self
    }

    // `event_enabled` rejects the event with this message.
    pub fn dropping(mut self, message: &'static str) -> Self {
        self.dropped = message;

        self
    }

    pub fn panicking_on(mut self, message: &'static str) -> Self {
        self.panics_on = message;

        self
    }

    // Emits an event of its own while it handles a new span, new field values or an event, and
    // writes `echo` for each attempt.
    pub fn echoing(mut self) -> Self {
        self.echoes = true;

        self
    }

    fn line(&self, text: String) {
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        writeln!(file, "{text}").unwrap();
    }

    fn echo(&self) {
        if self.echoes {
            self.line("echo".to_owned());
            tracing::info!(target: "shop", "echo");
        }
    }
}

impl Layer<Registry> for Recorder {
    fn on_register_dispatch(&self, _: &Dispatch) {
        self.line("registered".to_owned());
    }

    fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
        if metadata.is_span() {
            self.line(format!("callsite {}", metadata.name()));
        }

        Interest::always()
    }

    fn enabled(&self, metadata: &Metadata<'_>, _: Context<'_, Registry>) -> bool {
        metadata.target() != self.skipped
    }

    fn event_enabled(&self, event: &Event<'_>, _: Context<'_, Registry>) -> bool {
        message(event) != self.dropped
    }

    fn on_new_span(&self, attrs: &Attributes<'_>, _: &Id, _: Context<'_, Registry>) {
        self.line(format!("new {}", attrs.metadata().name()));
        self.echo();
    }

    fn on_record(&self, id: &Id, _: &Record<'_>, ctx: Context<'_, Registry>) {
        self.line(format!("record {}", name(&ctx, id)));
        self.echo();
    }

    fn on_follows_from(&self, id: &Id, follows: &Id, ctx: Context<'_, Registry>) {
        self.line(format!(
            "follows {} {}",
            name(&ctx, id),
            name(&ctx, follows)
        ));
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, Registry>) {
        let message = message(event);
        assert!(message != self.panics_on, "the layer panicked");

        let scope: Vec<_> = ctx
            .event_scope(event)
            .map(|scope| scope.from_root().map(|span| span.name()).collect())
            .unwrap_or_default();
        self.line(format!("{} {message} {scope:?}", event.metadata().level()));
        self.echo();
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, Registry>) {
        self.line(format!("enter {}", name(&ctx, id)));
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, Registry>) {
        self.line(format!("exit {}", name(&ctx, id)));
    }

    fn on_close(&self, id: Id, ctx: Context<'_, Registry>) {
        self.line(format!("close {}", name(&ctx, &id)));
    }
}

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

fn message(event: &Event<'_>) -> String {
    let mut message = Message::default();
    event.record(&mut message);

    message.0
}

fn name(ctx: &Context<'_, Registry>, id: &Id) -> &'static str {
    ctx.span(id).map_or("?", |span| span.name())
}
