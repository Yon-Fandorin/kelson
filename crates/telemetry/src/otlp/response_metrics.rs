use std::fmt;

use opentelemetry::{
    KeyValue,
    metrics::{Counter, Meter},
};
use tracing::{
    Event, Metadata,
    field::{Field, Visit},
};

const FIELDS: [&str; 3] = ["error.code", "error.kind", "transport"];

pub struct ResponseMetrics(Counter<u64>);

// The values of `FIELDS` in one event.
#[derive(Default)]
struct Labels {
    values: [String; FIELDS.len()],
    invalid: bool,
}

impl ResponseMetrics {
    pub fn new(meter: Meter) -> Self {
        Self(
            meter
                .u64_counter("kelson.errors")
                .with_unit("{error}")
                .with_description("Response errors that this process reported.")
                .build(),
        )
    }

    pub fn matches(metadata: &Metadata<'_>) -> bool {
        // Other diagnostics share the target.
        metadata.is_event() && metadata.target() == "kelson::error" && declared_once(metadata)
    }

    pub fn record(&self, event: &Event<'_>) {
        let Some([code, kind, transport]) = Labels::read(event) else {
            return;
        };

        self.0.add(
            1,
            &[
                KeyValue::new("code", code),
                KeyValue::new("kind", kind),
                KeyValue::new("transport", transport),
            ],
        );
    }
}

impl Labels {
    fn read(event: &Event<'_>) -> Option<[String; FIELDS.len()]> {
        let mut labels = Self::default();
        event.record(&mut labels);
        if labels.invalid || labels.values.iter().any(String::is_empty) {
            return None;
        }

        Some(labels.values)
    }
}

impl Visit for Labels {
    fn record_str(&mut self, field: &Field, value: &str) {
        let Some(index) = FIELDS.iter().position(|name| *name == field.name()) else {
            return;
        };

        let slot = &mut self.values[index];
        if value.is_empty() || !slot.is_empty() {
            self.invalid = true;

            return;
        }

        *slot = value.to_owned();
    }

    fn record_debug(&mut self, field: &Field, _: &dyn fmt::Debug) {
        // Never format the message or turn a display wrapper into a label.
        self.invalid |= FIELDS.contains(&field.name());
    }
}

fn declared_once(metadata: &Metadata<'_>) -> bool {
    // A value of `field::Empty` can hide a duplicate declaration from the visitor.
    let fields = metadata.fields();

    FIELDS
        .iter()
        .all(|name| fields.iter().filter(|field| field.name() == *name).count() == 1)
}
