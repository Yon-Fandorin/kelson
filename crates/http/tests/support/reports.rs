use std::{
    fmt,
    sync::{Arc, Mutex},
};

use tracing::{
    Event,
    field::{Field, Visit},
};
use tracing_subscriber::{Layer, Registry, layer::Context};

#[derive(Clone, Default)]
pub struct Reports(pub Arc<Mutex<Vec<String>>>);

impl Layer<Registry> for Reports {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, Registry>) {
        if event.metadata().target() == "kelson::error" {
            event.record(&mut self.clone());
        }
    }
}

impl Visit for Reports {
    fn record_str(&mut self, field: &Field, text: &str) {
        if field.name() == "error.code" {
            self.0.lock().unwrap().push(text.to_owned());
        }
    }

    fn record_debug(&mut self, _: &Field, _: &dyn fmt::Debug) {}
}
