//! Emits the events of one output format, for the parent process to read.

use std::{
    fmt, fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use kelson_telemetry::{Config, Error, Format, init};
use tracing::{Dispatch, Span, dispatcher, field, subscriber};
use tracing_subscriber::Registry;

use super::{
    direct::{exercise_direct_events, exercise_direct_spans},
    support::LIMIT,
};

pub const PROBE: &str = "KELSON_TELEMETRY_TEST_FORMAT";

pub fn emit(format: &str) {
    match format {
        "pretty" => emit_pretty().unwrap(),
        "json" => emit_json().unwrap(),
        other => panic!("unknown probe {other}"),
    }

    exercise_spans();

    // No handle is left to flush standard error, so stay until the
    // parent has read the last event.
    fs::File::create_new("complete").unwrap();
    wait_for_release();
}

fn emit_pretty() -> Result<(), Error> {
    // Allow the internal root through the level filter to verify that it stays hidden.
    let handle = init(Config::default().level("info,kelson::telemetry::export=trace"))?;
    tracing::info!(target: "shop", "service ready");
    tracing::debug!(target: "shop", "below threshold");

    let mut evaluated = false;
    tracing::debug!(
        target: "kelson::error",
        {
            error.code = "shop.missing",
            error.kind = "not_found",
            transport = {
                evaluated = true;
                "http"
            }
        }, "disabled"
    );
    assert!(!evaluated);

    exercise_direct_events(&handle)?;

    exercise_direct_spans(&handle)
}

fn emit_json() -> Result<(), Error> {
    let config = Config::default()
        .format(Format::Json)
        .level("off, shop = INFO");
    let handle = init(config)?;
    log_batch("started");
    dispatcher::with_default(&Dispatch::none(), || handle.set_level("info"))?;
    log_batch("after scope");
    log_query("disabled");

    handle.set_level("shop::db=off,shop::db=debug,shop=warn")?;
    log_query("enabled");
    tracing::info!(target: "shop", "no longer enabled");
    tracing::error!(target: "unrelated", "no default");

    exercise_direct_events(&handle)?;
    exercise_direct_spans(&handle)?;
    handle.set_level("off,info")?;
    drop(handle);
    log_query("disabled again");
    tracing::info!(target: "unrelated", "after drop");

    Ok(())
}

struct NestedField<'a>(&'a Span);

impl fmt::Debug for NestedField<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        tracing::info!("nested log");
        self.0.record("nested", 1);
        let metadata = self.0.metadata().unwrap();
        drop(Span::child_of(
            self.0.id(),
            metadata,
            &metadata.fields().value_set(&[]),
        ));

        f.write_str("outer value")
    }
}

fn exercise_spans() {
    let parent = tracing::info_span!("parent");
    let child = tracing::info_span!(parent: &parent, "child");
    assert!(!child.is_disabled());
    drop(parent);
    subscriber::with_default(Registry::default(), || drop(child));

    let active = tracing::info_span!("active", outer = field::Empty, nested = field::Empty);
    let _entered = active.enter();
    active.record("outer", field::debug(NestedField(&active)));
    tracing::info!("after update");
}

fn log_batch(message: &str) {
    tracing::info!(target: "shop", orders = 3, "{message}");
}

fn log_query(message: &str) {
    // Reuse one callsite across filter changes.
    tracing::debug!(target: "shop::db::pool", "{message}");
}

// In the probe, wait for the parent to write `release` in the current
// directory.
fn wait_for_release() {
    let start = Instant::now();
    while !Path::new("release").exists() {
        assert!(start.elapsed() < LIMIT, "not released");
        thread::sleep(Duration::from_millis(5));
    }
}
