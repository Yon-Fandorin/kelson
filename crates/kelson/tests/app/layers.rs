//! Layers that the application adds to the subscriber.

use std::{fs, sync::Arc};

use kelson::{
    App,
    telemetry::tracing_subscriber::{
        Layer,
        filter::{LevelFilter, filter_fn},
        fmt,
    },
};

use crate::probe::Probe;

#[test]
fn added_layers_filter_apart_from_the_configured_level_and_each_other() {
    let mut probe = Probe::start_with("layers", |command| {
        command.env("KELSON__TELEMETRY__LEVEL", "warn");
    });
    probe.finish(0);

    let read = |file| fs::read_to_string(probe.directory.path().join(file)).unwrap();
    let detailed = read("detailed.log");
    for marker in ["detail-marker", "token-marker", "careful-marker"] {
        assert!(detailed.contains(marker), "{marker}: {detailed}");
    }

    let picky = read("picky.log");
    assert!(picky.contains("detail-marker"), "{picky}");
    assert!(picky.contains("careful-marker"), "{picky}");
    assert!(!picky.contains("token-marker"), "{picky}");

    let stderr = probe.stderr();
    assert!(stderr.contains("careful-marker"), "{stderr}");
    assert!(!stderr.contains("detail-marker"), "{stderr}");
    assert!(!stderr.contains("token-marker"), "{stderr}");
}

// Adds a layer that filters by level and one that rejects a target in `enabled`.
pub async fn check_layers() {
    let file = |name| Arc::new(fs::File::create(name).unwrap());
    let detailed = fmt::layer()
        .json()
        .with_writer(file("detailed.log"))
        .with_filter(LevelFilter::DEBUG);
    let picky = fmt::layer()
        .json()
        .with_writer(file("picky.log"))
        .and_then(filter_fn(|metadata| metadata.target() != "secret"));

    App::new("shop")
        .log_layer(detailed)
        .log_layer(picky)
        .run_with(|_| async {
            tracing::debug!(target: "shop", "detail-marker");
            tracing::info!(target: "secret", "token-marker");
            tracing::warn!(target: "shop", "careful-marker");

            Ok(())
        })
        .await
        .unwrap();
}
