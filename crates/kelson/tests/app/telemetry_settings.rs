//! Checks which settings prevent startup and what the diagnostics reveal.

use kelson::{App, RunError, StartupError, config::Config, telemetry};

#[cfg(feature = "otlp")]
#[tokio::test]
async fn header_errors_hide_unvalidated_names() {
    for value in [r#""b""#, r#""""#, "42", r#""${MISSING}""#] {
        let file = format!(
            r#"[telemetry]
otlp = "http://127.0.0.1:1"

[telemetry.otlp_headers]
"Bearer secret-marker" = "a"
"bearer secret-marker" = {value}
"#
        );
        let error = App::new("shop")
            .configure(|config| config.file_text("kelson.toml", &file).without_environment())
            .run_with(|_| async { Ok(()) })
            .await
            .unwrap_err();
        let message = format!("{error} {error:?}");
        assert!(!message.contains("secret-marker"), "{message}");
        let RunError::Startup(StartupError::Config(diagnostic)) = error else {
            panic!("expected a configuration error: {message}");
        };
        assert_eq!(diagnostic.key, "telemetry.otlp_headers", "{value}");
        assert_eq!(diagnostic.origin, "kelson.toml", "{value}");
        assert_eq!(diagnostic.line, Some(6), "{value}");
    }
}

// Expects an invalid telemetry setting to fail startup without showing
// its value.
pub async fn check_invalid() {
    let app = App::new("shop");
    let stop = app.shutdown_handle();
    let error = app.run().await.unwrap_err();
    stop.request_shutdown();
    assert_eq!(stop.requested_at(), None);
    assert!(
        matches!(error, RunError::Startup(StartupError::Config(_))),
        "{error:?}"
    );
    let text = error.to_string();
    assert!(text.contains("KELSON__TELEMETRY__LEVEL"));
    assert!(text.contains("telemetry.level"));
    assert!(!text.contains("sensitive"));
    telemetry::init(telemetry::Config::default()).unwrap();
}

// Expects each invalid telemetry setting to fail startup under its key, without installing the
// global subscriber.
pub async fn check_invalid_telemetry() {
    assert_eq!(
        rejected_setting(|config| config.override_value("telemetry.format", "yaml")).await,
        ("telemetry.format".to_owned(), "expected pretty or json")
    );
    assert_eq!(
        rejected_setting(|config| config.override_value("telemetry.trace_sample_ratio", 1.0)).await,
        (
            "telemetry.trace_sample_ratio".to_owned(),
            "requires telemetry.otlp"
        )
    );
    #[cfg(feature = "otlp")]
    assert_eq!(
        rejected_setting(|config| {
            config
                .override_value("telemetry.otlp", "http://127.0.0.1:1")
                .override_value("telemetry.trace_sample_ratio", 2.0)
        })
        .await,
        (
            "telemetry.trace_sample_ratio".to_owned(),
            "expected a fraction from 0 to 1"
        )
    );
    assert_eq!(
        rejected_setting(|config| {
            config.override_value("telemetry.otlp_headers.authorization", "secret-marker")
        })
        .await,
        (
            "telemetry.otlp_headers".to_owned(),
            "requires telemetry.otlp"
        )
    );
    #[cfg(feature = "otlp")]
    check_invalid_headers().await;
    check_invalid_protocol().await;
    telemetry::init(telemetry::Config::default()).unwrap();
}

// Expects each unusable export protocol setting to fail startup under its key.
async fn check_invalid_protocol() {
    assert_eq!(
        rejected_setting(|config| config.override_value("telemetry.otlp_protocol", "grpc")).await,
        (
            "telemetry.otlp_protocol".to_owned(),
            "requires telemetry.otlp"
        )
    );
    #[cfg(feature = "otlp")]
    for (protocol, endpoint, key, reason) in [
        (
            "http/json",
            "http://127.0.0.1:1",
            "telemetry.otlp_protocol",
            "expected grpc or http/protobuf",
        ),
        #[cfg(feature = "otlp-grpc")]
        (
            "grpc",
            "http://127.0.0.1:1/otlp",
            "telemetry.otlp",
            "expected a gRPC address without a path",
        ),
        #[cfg(not(feature = "otlp-grpc"))]
        (
            "grpc",
            "http://127.0.0.1:1",
            "telemetry.otlp_protocol",
            "enable the kelson otlp-grpc feature",
        ),
    ] {
        let rejected = rejected_setting(|config| {
            config
                .override_value("telemetry.otlp", endpoint)
                .override_value("telemetry.otlp_protocol", protocol)
        })
        .await;

        assert_eq!(rejected, (key.to_owned(), reason));
    }
}

// Expects each unusable export header to fail startup under its key.
#[cfg(feature = "otlp")]
async fn check_invalid_headers() {
    for (headers, key, reason) in [
        (
            &[("bad name", "secret-marker")][..],
            "telemetry.otlp_headers",
            "invalid header name",
        ),
        (
            &[("authorization", "secret-marker\n")],
            "telemetry.otlp_headers.authorization",
            "invalid header value",
        ),
        (
            &[("Content-Type", "secret-marker")],
            "telemetry.otlp_headers.Content-Type",
            "the transport reserves this header, so it cannot be set",
        ),
        // TOML keys are case sensitive and header names are not.
        (
            &[
                ("authorization", "secret-marker"),
                ("Authorization", "secret-marker"),
            ],
            "telemetry.otlp_headers",
            "header names ignore case, so remove one",
        ),
        (
            &[("authorization", "")],
            "telemetry.otlp_headers",
            "empty secret",
        ),
    ] {
        let rejected = rejected_setting(|config| {
            headers.iter().fold(
                config.override_value("telemetry.otlp", "http://127.0.0.1:1"),
                |config, (name, value)| {
                    config.override_value(&format!("telemetry.otlp_headers.{name}"), value)
                },
            )
        })
        .await;

        assert_eq!(rejected, (key.to_owned(), reason));
    }
}

// Returns the key and reason of the configuration error that the settings cause.
async fn rejected_setting(configure: impl FnOnce(Config) -> Config) -> (String, &'static str) {
    let result = App::new("shop")
        .configure(|config| configure(config.without_files().without_environment()))
        .run_with(|_| async { Ok(()) })
        .await;
    let Err(RunError::Startup(StartupError::Config(error))) = result else {
        panic!("expected a configuration error: {result:?}");
    };

    (error.key, error.reason)
}

// Expects an OTLP endpoint error that hides the endpoint and names the
// missing feature when there is one.
pub async fn check_endpoint() {
    let error = App::new("shop").run().await.unwrap_err();
    assert!(
        matches!(error, RunError::Startup(StartupError::Config(_))),
        "{error:?}"
    );
    let error = error.to_string();
    assert!(error.contains("telemetry.otlp"));
    assert!(!error.contains("sensitive"));
    assert_eq!(
        error.contains("enable the kelson otlp feature"),
        !cfg!(feature = "otlp")
    );
}
