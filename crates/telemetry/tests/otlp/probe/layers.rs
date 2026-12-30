use std::{fs, sync::Arc};

use kelson_telemetry::{
    Config,
    tracing_subscriber::{
        Layer,
        filter::{LevelFilter, filter_fn},
        fmt,
    },
};
use tracing::Level;

use crate::{
    field_panic::panic_midway_through_a_debug_event,
    support::{LIMIT, json_event},
};

// Two application layers: one asks for DEBUG and one rejects a target in `enabled`. The layer
// outputs are checked here, and the parent checks what the collector received.
pub fn emit_under_app_layers(config: Config) {
    let file = |name| Arc::new(fs::File::create(name).unwrap());
    let detailed = fmt::layer()
        .json()
        .with_writer(file("detailed.log"))
        .with_filter(LevelFilter::DEBUG);
    let picky = fmt::layer()
        .json()
        .with_writer(file("picky.log"))
        .and_then(filter_fn(|metadata| metadata.target() != "secret"));
    let handle =
        kelson_telemetry::init_with(config, vec![detailed.boxed(), picky.boxed()]).unwrap();
    // The configured level is `info`, and only a layer wants more.
    assert!(tracing::enabled!(target: "shop", Level::DEBUG));

    tracing::info!(target: "shop", "ready");
    tracing::debug!(target: "shop", "detail");
    tracing::info!(target: "secret", "token");
    {
        let _vault = tracing::info_span!(target: "secret", "vault").entered();
        tracing::info!(target: "shop", "inside vault");
    }

    {
        let _query = tracing::debug_span!(target: "shop", "query").entered();
        tracing::info!(target: "shop", "inside query");
    }

    handle.shutdown().unwrap();
    assert!(handle.flush_stderr(LIMIT));

    let detailed = fs::read_to_string("detailed.log").unwrap();
    for message in ["ready", "detail", "token", "inside vault", "inside query"] {
        json_event(&detailed, message);
    }

    assert_eq!(
        json_event(&detailed, "inside vault")["span"]["name"],
        "vault"
    );
    assert_eq!(
        json_event(&detailed, "inside query")["span"]["name"],
        "query"
    );

    let picky = fs::read_to_string("picky.log").unwrap();
    for message in ["ready", "detail", "inside vault", "inside query"] {
        json_event(&picky, message);
    }

    assert!(!picky.contains("token"), "{picky}");
    assert!(json_event(&picky, "inside vault").get("span").is_none());
}

// A layer panics while it formats a DEBUG event, which standard error and the collector do not
// receive. The parent checks what they received afterwards.
pub fn panic_in_an_app_layer(config: Config) {
    let file = Arc::new(fs::File::create("layer.log").unwrap());
    let layer = fmt::layer()
        .json()
        .with_writer(file)
        .with_filter(LevelFilter::DEBUG);
    let handle = kelson_telemetry::init_with(config, [layer.boxed()]).unwrap();

    panic_midway_through_a_debug_event();

    handle.shutdown().unwrap();
    assert!(handle.flush_stderr(LIMIT));
}
