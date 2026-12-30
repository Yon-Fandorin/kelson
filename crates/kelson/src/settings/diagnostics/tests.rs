use kelson_config::Config;
use kelson_telemetry::Error;

use super::{StartupError, startup_error};

#[test]
fn header_conflicts_name_the_variable_and_the_replacement_setting() {
    let settings = Config::new()
        .file_text(
            "kelson.toml",
            "[telemetry.otlp_headers]\nx = 'secret-marker'",
        )
        .without_environment()
        .load()
        .unwrap();

    for variable in [
        "OTEL_EXPORTER_OTLP_HEADERS",
        "OTEL_EXPORTER_OTLP_TRACES_HEADERS",
        "OTEL_EXPORTER_OTLP_LOGS_HEADERS",
        "OTEL_EXPORTER_OTLP_METRICS_HEADERS",
    ] {
        let error = startup_error(&settings, Error::OtlpEnvironment { variable });
        let message = error.to_string();
        assert!(message.contains(variable), "{message}");
        assert!(message.contains("telemetry.otlp_headers"), "{message}");
        assert!(!message.contains("OtlpConfig::header"), "{message}");
        assert!(!message.contains("secret-marker"), "{message}");
        let StartupError::Config(diagnostic) = error else {
            panic!("expected a configuration error: {message}");
        };

        assert_eq!(diagnostic.origin, variable);
        assert_eq!(diagnostic.line, None);
        assert_eq!(diagnostic.key, "telemetry.otlp_headers");
    }

    let error = Error::OtlpEnvironment {
        variable: "OTEL_SDK_DISABLED",
    };
    assert!(matches!(
        startup_error(&settings, error),
        StartupError::Telemetry(Error::OtlpEnvironment {
            variable: "OTEL_SDK_DISABLED"
        })
    ));
}
