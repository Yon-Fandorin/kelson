//! Holds the meter provider until shutdown takes it.

use std::sync::{Arc, Mutex, PoisonError};

use opentelemetry::{
    InstrumentationScope,
    metrics::{Meter, MeterProvider, NoopMeterProvider},
};
use opentelemetry_sdk::metrics::SdkMeterProvider;

// Shared with OpenTelemetry's globals. Shutdown empties it, so that neither they nor the
// subscriber keep the SDK provider and its observable callbacks alive.
#[derive(Clone)]
pub struct Meters(Arc<Mutex<Option<SdkMeterProvider>>>);

impl Meters {
    pub fn new(provider: SdkMeterProvider) -> Self {
        Self(Arc::new(Mutex::new(Some(provider))))
    }

    pub fn current(&self) -> Option<SdkMeterProvider> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn take(&self) -> Option<SdkMeterProvider> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl MeterProvider for Meters {
    fn meter_with_scope(&self, scope: InstrumentationScope) -> Meter {
        match self.current() {
            Some(provider) => provider.meter_with_scope(scope),
            None => NoopMeterProvider::new().meter_with_scope(scope),
        }
    }
}
