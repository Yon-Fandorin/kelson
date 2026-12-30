//! Settings and environment variables that `init` rejects, and the headers it sends.

#[cfg(feature = "otlp-grpc")]
use kelson_telemetry::OtlpProtocol;
use kelson_telemetry::{Config, Error, OtlpConfig, init};

use super::{assertions::UNENCRYPTED, collector::capture};

#[test]
fn reject_invalid_settings_before_installation() {
    for endpoint in [
        "",
        "ftp://localhost",
        "http:///missing",
        "https://localhost:0",
        "http://user:secret-marker@localhost",
        "http://user:secret-marker@localhost/otlp",
        "http://localhost?secret-marker",
        "http://localhost#secret-marker",
        "http://localhost/otlp?secret-marker",
        "http://localhost/otlp#secret-marker",
        "http://localhost/otlp secret-marker",
        "http://localhost/otlp\\secret-marker",
        "http://localhost\\",
        "http://%6cocalhost",
        "http://localhost ",
        "http://local\thost",
        "http://localhost\u{0001}",
        "http://localhost:",
    ] {
        let settings = OtlpConfig::new("shop", endpoint);
        assert!(
            !format!("{settings:?}").contains("secret-marker"),
            "{endpoint}"
        );
        let error = init(Config::default().otlp(settings)).unwrap_err();
        assert!(
            matches!(error, Error::InvalidOtlpEndpoint),
            "{endpoint}: {error:?}"
        );
        assert!(!error.to_string().contains("secret-marker"), "{endpoint}");
    }

    let settings = OtlpConfig::new("shop", "http://localhost:4318");
    for ratio in [-0.1, 1.1, f64::INFINITY, f64::NAN] {
        let config = Config::default().otlp(settings.clone().trace_sample_ratio(ratio));
        assert!(
            matches!(init(config), Err(Error::InvalidSampleRatio)),
            "{ratio}"
        );
    }

    let blank = OtlpConfig::new(" ", "https://localhost");
    assert!(matches!(
        init(Config::default().otlp(blank)),
        Err(Error::InvalidServiceName)
    ));
}

#[test]
fn reject_headers_that_cannot_be_sent_without_their_values() {
    let rejection = |name: &str, value: &str| {
        let settings = OtlpConfig::new("shop", "http://localhost:4318").header(name, value);
        let error = init(Config::default().otlp(settings)).unwrap_err();
        let text = format!("{error:?} {error}");
        assert!(!text.contains("secret-marker"), "{name:?}: {text}");

        error
    };

    // A misplaced value can arrive as the name, so an invalid name is not repeated.
    for name in ["", "x-tenant:", "Bearer secret-marker"] {
        let error = rejection(name, "shop");
        assert!(
            matches!(error, Error::InvalidOtlpHeaderName),
            "{name:?}: {error:?}"
        );
    }

    for value in [
        "secret-marker\n",
        "secret-marker\r\nx-tenant: shop",
        "secret-marker\0",
        "secret-marker-é",
    ] {
        let error = rejection("Authorization", value);
        assert!(
            matches!(&error, Error::InvalidOtlpHeaderValue { name } if name == "Authorization"),
            "{value:?}: {error:?}"
        );
    }

    for name in [
        "connection",
        "content-encoding",
        "content-length",
        "Content-Type",
        "host",
        "keep-alive",
        "proxy-connection",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
    ] {
        let error = rejection(name, "secret-marker");
        assert!(
            matches!(&error, Error::ReservedOtlpHeader { name: reserved } if reserved == name),
            "{name}: {error:?}"
        );
    }
}

#[test]
fn reject_too_many_headers_before_installation() {
    capture("too-many-headers");
}

#[cfg(feature = "otlp-grpc")]
#[test]
fn reject_what_grpc_cannot_carry() {
    let grpc = |endpoint: &str| OtlpConfig::new("shop", endpoint).protocol(OtlpProtocol::Grpc);
    let rejection = |settings: OtlpConfig| {
        let error = init(Config::default().otlp(settings)).unwrap_err();
        assert!(!format!("{error:?} {error}").contains("secret-marker"));

        error
    };

    for endpoint in ["http://localhost:4317/otlp", "https://collector.example/v1"] {
        let error = rejection(grpc(endpoint));
        assert!(
            matches!(error, Error::OtlpGrpcPath),
            "{endpoint}: {error:?}"
        );
    }

    for name in ["grpc-timeout", "Grpc-Status", "x-trace-bin"] {
        let error = rejection(grpc("http://localhost:4317").header(name, "secret-marker"));
        assert!(
            matches!(&error, Error::ReservedOtlpHeader { name: reserved } if reserved == name),
            "{name}: {error:?}"
        );
    }
}

#[test]
fn send_headers_with_every_signal_under_the_collector_path() {
    let data = capture("headers");

    let mut lines: Vec<_> = data.requests.iter().map(|r| r.line.as_str()).collect();
    lines.sort_unstable();
    lines.dedup();
    assert_eq!(
        lines,
        [
            "POST /ingest/otlp/v1/logs HTTP/1.1",
            "POST /ingest/otlp/v1/metrics HTTP/1.1",
            "POST /ingest/otlp/v1/traces HTTP/1.1",
        ]
    );
    for request in &data.requests {
        for header in [
            "authorization: Bearer secret-marker%20as-written",
            "user-agent: shop-secret-marker",
            "x-tenant: shop",
        ] {
            assert!(request.headers.iter().any(|h| h == header), "{request:?}");
        }
    }

    // The probe logs every level, including the HTTP client's `log` records.
    assert!(data.stderr.contains("TRACE"), "{}", data.stderr);
    let bridged = r#""log.target":"reqwest"#;
    assert!(data.stderr.contains(bridged), "{}", data.stderr);
    assert!(!data.stderr.contains("secret-marker"), "{}", data.stderr);
    assert!(!data.stderr.contains(UNENCRYPTED), "{}", data.stderr);
}

#[test]
fn warn_once_about_headers_sent_unencrypted_to_another_host() {
    for (case, warnings) in [
        ("plaintext-remote", 1),
        ("plaintext-remote-without-headers", 0),
        ("https-remote", 0),
    ] {
        let data = capture(case);
        assert_eq!(data.stderr.matches(UNENCRYPTED).count(), warnings, "{case}");
        assert!(!data.stderr.contains("secret-marker"), "{case}");
    }
}

#[test]
fn plain_http_exports_with_empty_variables_or_missing_certificates() {
    for case in [
        "empty-environment",
        #[cfg(target_os = "linux")]
        "http-without-roots",
    ] {
        let data = capture(case);
        assert_eq!(data.logs.len(), 1, "{case}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn missing_system_certificates_reach_the_caller_as_setup_causes() {
    capture("https-without-roots");
}

#[test]
fn reject_conflicting_environment_and_preserve_the_global_slot() {
    for (variable, value) in [
        ("OTEL_EXPORTER_OTLP_HEADERS", "key=secret-marker"),
        ("OTEL_EXPORTER_OTLP_TRACES_HEADERS", "key=secret-marker"),
        ("OTEL_EXPORTER_OTLP_LOGS_HEADERS", "key=secret-marker"),
        ("OTEL_EXPORTER_OTLP_METRICS_HEADERS", "key=secret-marker"),
        ("OTEL_SDK_DISABLED", "TRUE"),
        ("OTEL_BSP_MAX_QUEUE_SIZE", "0"),
        ("OTEL_BSP_MAX_EXPORT_BATCH_SIZE", "0"),
        ("OTEL_BLRP_MAX_QUEUE_SIZE", "0"),
        ("OTEL_BLRP_MAX_EXPORT_BATCH_SIZE", "0"),
        ("OTEL_BLRP_MAX_QUEUE_SIZE", "1000001"),
        ("OTEL_BSP_SCHEDULE_DELAY", "0"),
        ("OTEL_BLRP_SCHEDULE_DELAY", "0"),
        ("OTEL_METRIC_EXPORT_INTERVAL", "0"),
        ("OTEL_METRIC_EXPORT_INTERVAL", "4294967296"),
        ("OTEL_METRIC_EXPORT_INTERVAL", "many"),
    ] {
        let case = format!("env:{variable}={value}");
        let data = capture(&case);
        assert!(
            data.logs.is_empty() && data.spans.is_empty() && data.metrics.is_empty(),
            "{case}"
        );
        assert!(!data.stderr.contains("secret-marker"), "{case}");
    }
}
