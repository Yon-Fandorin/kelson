//! Exercises counters and observable callbacks while handles drop and exporters shut down.

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use kelson_error::{Error as ResponseError, Kind};
use kelson_telemetry::{Config, Error};

use super::steps::{init, report, wait_for};
use crate::support::LIMIT;

// Upper bound on a stalled shutdown: the documented ten seconds plus three seconds of slack.
const STALLED_SHUTDOWN_LIMIT: Duration = Duration::from_secs(13);

pub fn record_after_drop(config: Config) {
    let handle = kelson_telemetry::init(config).unwrap();
    let counter = handle.meter("shop").unwrap().u64_counter("orders").build();
    drop(handle);

    counter.add(9, &[]);
    report(ResponseError::from_kind(Kind::NotFound), "http");
    wait_for("recorded");
}

pub fn release_callback(config: Config) {
    let handle = init(config).unwrap();
    let value = Arc::new(7);
    let weak = Arc::downgrade(&value);

    {
        let meter = handle.meter("shop").unwrap();
        let _gauge = meter
            .u64_observable_gauge("pending")
            .with_callback(move |observer| observer.observe(*value, &[]))
            .build();
    }

    assert!(weak.upgrade().is_some());
    handle.shutdown().unwrap();
    assert!(weak.upgrade().is_none());
}

pub fn stall_callback(config: Config) {
    let handle = init(config).unwrap();
    let meter = handle.meter("shop").unwrap();
    let _gauge = meter
        .u64_observable_gauge("pending")
        .with_callback(|_| thread::sleep(LIMIT))
        .build();
    tracing::info_span!(target: "otlp::probe::export", "pending").in_scope(|| {
        tracing::info!(target: "otlp::probe::export", "before shutdown");
    });

    let start = Instant::now();
    let error = handle.shutdown().unwrap_err();
    // The SDK's metric reader gives up after five seconds, so a shutdown deadline shorter than
    // that would report `OtlpTimeout` instead.
    assert!(
        matches!(error, Error::OtlpShutdown { signal: "metrics" }),
        "{error:?}"
    );
    assert_eq!(
        handle.shutdown().unwrap_err().to_string(),
        error.to_string()
    );
    assert!(start.elapsed() < STALLED_SHUTDOWN_LIMIT);
    tracing::info!(target: "otlp::probe::export", "after failure");
}
