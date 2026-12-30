use std::{fmt, sync::Barrier, thread};

use kelson_error::{Error as ResponseError, Kind};
use kelson_telemetry::{Config, Error, opentelemetry::trace};

use super::steps::{enter_remote_parent, init, report};

struct LoggingField;

impl fmt::Debug for LoggingField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        tracing::info!("hidden during formatting");
        report(ResponseError::from_kind(Kind::Internal), "http");

        f.write_str("formatted")
    }
}

pub fn emit_signals(config: Config) {
    let start = Barrier::new(2);
    let (local, concurrent) = thread::scope(|scope| {
        let other_config = config.clone();
        let other = scope.spawn(|| {
            start.wait();

            init(other_config)
        });
        start.wait();

        (init(config), other.join().unwrap())
    });
    let handle = match (local, concurrent) {
        (Ok(h), Err(Error::AlreadyInitialized)) | (Err(Error::AlreadyInitialized), Ok(h)) => h,
        result => panic!("expected one installation, got {result:?}"),
    };

    let counter = handle.meter("shop").unwrap().u64_counter("orders").build();
    handle.set_level("off").unwrap();

    {
        let _parent =
            tracing::debug_span!(target: "tower_http::trace::make_span", "order").entered();
        let _child = tracing::info_span!("charge").entered();
        // The same report inside LoggingField::fmt must not increment the counter.
        report(ResponseError::from_kind(Kind::Internal), "http");
        tracing::error!("hidden by off");
        counter.add(7, &[]);

        handle.set_level("info,hyper=debug").unwrap();
        tracing::info!(field = ?LoggingField, "paid");
        tracing::warn!(target: "opentelemetry-otlp", "SDK warning");
        let _transport =
            tracing::info_span!(target: "hyper::client", "transport", field = ?LoggingField);
        tracing::debug!(
            n = {
                tracing::info!("hidden field");
                1
            },
            "hidden outer"
        );
        tracing::info!(
            n = {
                tracing::info!("nested");
                2
            },
            "outer"
        );
        let _excluded = tracing::info_span!(target: "hyper::client", "excluded", n = {
            tracing::info!("nested span");
            3
        });
        tracing::debug!(target: "hyper::client", "local only");
        log_query("hidden by info");

        handle.set_level("trace").unwrap();
        assert!(handle.set_level("shop=").is_err());
        log_query("debug enabled");
    }

    let other = handle.clone();
    thread::scope(|scope| {
        let first = scope.spawn(|| other.shutdown());
        handle.shutdown().unwrap();
        first.join().unwrap().unwrap();
    });

    handle.shutdown().unwrap();
    assert!(handle.meter("shop").is_none());
    handle.set_level("info").unwrap();
    tracing::info!("after shutdown");
}

fn log_query(message: &str) {
    tracing::debug!(target: "shop", "{message}");
}

pub fn emit_under_remote_parent(config: Config, sampled: bool) {
    let handle = init(config).unwrap();
    let flags = if sampled {
        trace::TraceFlags::SAMPLED
    } else {
        trace::TraceFlags::default()
    };

    {
        let _parent = enter_remote_parent(flags);
        drop(tracing::info_span!("request"));
    }

    handle.shutdown().unwrap();
}

pub fn warn_from_transport_targets(config: Config) {
    macro_rules! warn_from {
        ($($target:literal),+) => {$(
            tracing::warn!(target: $target, "from {}", $target);
            tracing::warn!(target: concat!($target, "::child"), "from {}::child", $target);
        )+};
    }

    let handle = init(config).unwrap();
    warn_from!(
        "hyper",
        "hyper_util",
        "h2",
        "reqwest",
        "rustls",
        "rustls_platform_verifier",
        "want",
        "tokio",
        "mio"
    );
    tracing::warn!(target: "tokio_jobs", "from tokio_jobs");
    handle.shutdown().unwrap();
}
