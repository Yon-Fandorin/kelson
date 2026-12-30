//! Steps that more than one probe takes.

use std::{
    fs,
    path::Path,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

use kelson_error::{Error as ResponseError, RenderContext, Renderer};
use kelson_telemetry::{
    Config, Error, Handle,
    opentelemetry::{
        Context, ContextGuard,
        trace::{SpanContext, SpanId, TraceContextExt, TraceFlags, TraceId, TraceState},
    },
};

use crate::support::LIMIT;

// Identity of the parent that the remote parent probes attach.
pub const REMOTE_TRACE: [u8; 16] = [7; 16];

pub const REMOTE_SPAN: [u8; 8] = [3; 8];

// Keep a handle to flush standard error before the probe exits. Probes that
// drop the last handle call `kelson_telemetry::init` directly and wait for
// the collector to record their metrics.
static INSTALLED: OnceLock<Handle> = OnceLock::new();

pub fn init(config: Config) -> Result<Handle, Error> {
    let handle = kelson_telemetry::init(config)?;
    let _ = INSTALLED.set(handle.clone());

    Ok(handle)
}

// Flushes the installed handle and tells the parent that the probe is complete.
pub fn finish() {
    if let Some(handle) = INSTALLED.get() {
        assert!(handle.flush_stderr(LIMIT));
    }

    fs::write("complete", []).unwrap();
}

// Makes the span of another service the current parent.
pub fn enter_remote_parent(flags: TraceFlags) -> ContextGuard {
    let parent = SpanContext::new(
        TraceId::from_bytes(REMOTE_TRACE),
        SpanId::from_bytes(REMOTE_SPAN),
        flags,
        true,
        TraceState::default(),
    );

    Context::new().with_remote_span_context(parent).attach()
}

pub fn report(error: ResponseError, transport: &str) {
    let rendered = Renderer::new().render(&error, &RenderContext::new());
    error.report(transport, &rendered);
}

pub fn wait_for(file: &str) {
    let start = Instant::now();
    while !Path::new(file).exists() {
        assert!(start.elapsed() < LIMIT / 2, "missing {file}");
        thread::sleep(Duration::from_millis(10));
    }
}
