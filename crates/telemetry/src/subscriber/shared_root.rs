//! The empty root span that stands in for spans which must not reach any output.

use tracing_core::{Level, Metadata, callsite::DefaultCallsite, metadata::Kind};

// Target of the shared root and of the OTLP exporter's own diagnostics. The crate
// documentation names it for local filters.
pub const DIAGNOSTICS: &str = "kelson::telemetry::export";

// Register the callsite at installation so filtering an event only compares identifiers.
static SITE: DefaultCallsite = DefaultCallsite::new(&METADATA);

pub static METADATA: Metadata<'static> = tracing_core::metadata! {
    name: "suppressed",
    target: DIAGNOSTICS,
    level: Level::TRACE,
    fields: &[],
    callsite: &SITE,
    kind: Kind::SPAN,
};

pub fn register() {
    SITE.register();
}

pub fn is_shared_root(metadata: &Metadata<'_>) -> bool {
    metadata.callsite() == METADATA.callsite()
}
