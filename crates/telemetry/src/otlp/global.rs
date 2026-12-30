//! Hands the trace and meter providers and a W3C propagator to OpenTelemetry's globals.

use opentelemetry::{global, propagation::TextMapCompositePropagator};
use opentelemetry_sdk::{
    propagation::{BaggagePropagator, TraceContextPropagator},
    trace::SdkTracerProvider,
};

use super::meters::Meters;

pub fn install(traces: SdkTracerProvider, meters: Meters) {
    global::set_tracer_provider(traces);
    global::set_meter_provider(meters);
    // The default propagator has no header fields. Keep one that the application chose.
    if global::get_text_map_propagator(|current| current.fields().next().is_none()) {
        global::set_text_map_propagator(TextMapCompositePropagator::new(vec![
            Box::new(TraceContextPropagator::new()),
            Box::new(BaggagePropagator::new()),
        ]));
    }
}
