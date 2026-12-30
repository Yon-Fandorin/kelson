//! Rejected settings and variables, and the headers that a setup sends.

use std::error::Error as _;

use kelson_telemetry::{Config, Error, Format, OtlpConfig, OtlpProtocol};

use super::steps::init;

pub fn check_setup_causes() {
    let check = |protocol| {
        let settings = OtlpConfig::new("shop", "https://localhost")
            .protocol(protocol)
            .header("authorization", "secret-marker");
        let error = init(Config::default().otlp(settings)).unwrap_err();
        assert!(
            matches!(error, Error::OtlpSetup { .. }),
            "{protocol:?}: {error:?}"
        );
        let source = error
            .source()
            .unwrap_or_else(|| panic!("{protocol:?}: {error:?}"));
        assert!(
            !error.to_string().contains(&source.to_string()),
            "{protocol:?}: {error:?}"
        );
        assert!(
            !format!("{error:?}").contains("secret-marker"),
            "{protocol:?}: {error:?}"
        );
    };

    check(OtlpProtocol::HttpProtobuf);
    #[cfg(feature = "otlp-grpc")]
    check(OtlpProtocol::Grpc);
}

pub fn reject_environment(config: Config, variable: &str) {
    let error = init(config).unwrap_err();
    assert!(
        matches!(error, Error::OtlpEnvironment { variable: named } if named == variable),
        "expected {variable}, got {error:?}"
    );

    let message = error.to_string();
    assert!(!format!("{error:?} {message}").contains("secret-marker"));
    assert!(message.contains(variable), "{message}");
    assert!(!message.contains("telemetry.otlp_headers"), "{message}");
    assert_eq!(
        message.contains("OtlpConfig::header"),
        variable.ends_with("_HEADERS"),
        "{message}"
    );

    let handle = init(Config::default()).unwrap();
    assert!(handle.meter("shop").is_none());
    handle.shutdown().unwrap();
}

pub fn reject_too_many_headers(origin: &str) {
    // HeaderMap holds 24,576 names, eight of which we leave for the transport.
    const HEADER_LIMIT: usize = 24_576 - 8;
    let mut settings = OtlpConfig::new("shop", origin);
    for index in 0..HEADER_LIMIT {
        settings = settings.header(format!("x-{index}"), "secret-marker");
    }

    let mut excess = settings.clone();
    for index in HEADER_LIMIT..=32_768 {
        excess = excess.header(format!("x-{index}"), "secret-marker");
    }

    for headers in [excess, settings.clone().header("extra", "secret-marker")] {
        let error = init(Config::default().otlp(headers)).unwrap_err();
        assert!(
            matches!(
                error,
                Error::OtlpSetup {
                    component: "header map",
                    ..
                }
            ),
            "{error:?}"
        );
        assert!(error.source().is_some(), "{error:?}");
        assert!(!format!("{error:?} {error}").contains("secret-marker"));
    }

    // Replacing a name still works at the limit, and a rejection leaves the global slot free.
    let config = Config::default().otlp(settings.header("X-0", "replacement"));
    init(config).unwrap().shutdown().unwrap();
}

// Exports all three signals with every level and the `log` bridge on, so that a header
// value printed anywhere reaches standard error.
pub fn send_with_headers(config: Config) {
    tracing_log::LogTracer::init().unwrap();
    let handle = init(config.level("trace")).unwrap();
    let counter = handle.meter("shop").unwrap().u64_counter("orders").build();
    tracing::info_span!("order").in_scope(|| {
        tracing::info!("paid");
        counter.add(1, &[]);
    });
    handle.shutdown().unwrap();
}

// Installs an exporter for a collector on another host and returns before anything is
// exported. The reserved `.invalid` domain never resolves.
pub fn install_remote(case: &str) {
    let endpoint = if case == "https-remote" {
        "https://collector.invalid"
    } else {
        "http://collector.invalid:4318"
    };

    let mut settings = OtlpConfig::new("shop", endpoint);
    if case != "plaintext-remote-without-headers" {
        settings = settings.header("authorization", "Bearer secret-marker");
    }

    init(Config::default().format(Format::Json).otlp(settings)).unwrap();
}
