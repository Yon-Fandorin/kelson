//! Exports that fail, reconnect or stall, and what a shutdown does about them.

use std::{
    thread,
    time::{Duration, Instant},
};

use kelson_telemetry::Config;
use tokio::{runtime::Builder, task};

use super::steps::{init, wait_for};

// Upper bound on a shutdown whose exports give up side by side after three seconds. Exports
// that wait for one another take six seconds or more.
const GIVE_UP_LIMIT: Duration = Duration::from_secs(5);

// Installs from a Tokio application runtime, records an event, ends that runtime, and
// only then records the last event and shuts down.
pub fn outlive_app_runtime(config: Config) {
    thread::spawn(move || {
        let app = Builder::new_current_thread().build().unwrap();
        let handle = app.block_on(async {
            let handle = task::spawn_blocking(move || init(config))
                .await
                .unwrap()
                .unwrap();
            tracing::info!("during the app runtime");

            handle
        });

        drop(app);
        tracing::info!("after the app runtime");
        handle.shutdown().unwrap();
    })
    .join()
    .unwrap();
}

// Records all three signals for a collector that never answers, and expects shutdown to
// give up on them in time.
pub fn give_up_on_collector(config: Config) {
    let handle = init(config).unwrap();
    let counter = handle.meter("shop").unwrap().u64_counter("orders").build();
    tracing::info_span!("order").in_scope(|| {
        tracing::info!("never delivered");
        counter.add(1, &[]);
    });

    let start = Instant::now();
    let _ = handle.shutdown();

    assert!(start.elapsed() < GIVE_UP_LIMIT, "{:?}", start.elapsed());
}

// Starts a batch while the collector's accept queue is full. After a connection timeout,
// sends the very next batch as soon as the collector opens the queue.
pub fn send_while_connecting(config: Config, reconnect: bool) {
    let handle = init(config).unwrap();
    let start = Instant::now();
    tracing::info!("first batch");
    if reconnect {
        wait_for("listening");
        tracing::info!("next batch");
    }

    handle.shutdown().unwrap();
    assert!(start.elapsed() > Duration::from_secs(3));
}

// Sends another batch once the client has closed the unresponsive connection.
pub fn send_to_dead_connection(config: Config) {
    let handle = init(config).unwrap();
    tracing::info!("never delivered");
    wait_for("closed");
    tracing::info!("next batch");
    let _ = handle.shutdown();
}

// Sends a batch whose export fails and then one whose export succeeds. With
// `fail_twice`, the export of a batch in between fails too.
pub fn send_batches(config: Config, level: &str, fail_twice: bool) {
    // Exercise the HTTP client's log bridge without exporting its own traffic.
    tracing_log::LogTracer::init().unwrap();
    let handle = init(config.level(level)).unwrap();

    tracing::info!(target: "tower_http::trace::on_response", "first batch");
    wait_for("rejected");

    if fail_twice {
        tracing::info!("second batch");
        wait_for("rejected-again");
    }

    tracing::info!("next batch");
    wait_for("accepted");
    handle.shutdown().unwrap();
}
