//! Starts the probe process that both collectors serve.

use std::{
    env,
    process::{Command, Stdio},
};

pub const PROBE: &str = "KELSON_OTLP_TEST";

// Returns the command of the probe process that runs `case`, with a hostile environment
// that explicit settings must override.
pub fn probe_command(case: &str) -> Command {
    let mut command = Command::new(env::current_exe().unwrap());
    for (key, _) in env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("OTEL_")
        {
            command.env_remove(key);
        }
    }

    command
        .args([
            "--exact",
            "signals::export_to_local_collector",
            "--nocapture",
        ])
        .env(PROBE, case)
        .env("OTEL_SERVICE_NAME", "unexpected")
        .env("OTEL_RESOURCE_ATTRIBUTES", "leak=secret-marker")
        .env("OTEL_EXPORTER_OTLP_ENDPOINT", "http://127.0.0.1:1")
        .env("OTEL_EXPORTER_OTLP_LOGS_ENDPOINT", "http://127.0.0.1:1")
        .env("OTEL_EXPORTER_OTLP_LOGS_TIMEOUT", "1")
        .env("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc")
        .env("OTEL_TRACES_SAMPLER", "always_off")
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("NO_PROXY", "")
        .env("OTEL_SDK_DISABLED", "false")
        .stdout(Stdio::null());
    // An `env:NAME=VALUE` case adds the setting that `init` must reject.
    if let Some((name, value)) = case
        .strip_prefix("env:")
        .and_then(|setting| setting.split_once('='))
    {
        command.env(name, value);
    }

    match case {
        "empty-environment" => {
            command
                .env("OTEL_EXPORTER_OTLP_HEADERS", "")
                .env("OTEL_BSP_MAX_QUEUE_SIZE", "");
        },
        "http-without-roots" | "https-without-roots" => {
            command
                .env("SSL_CERT_FILE", "missing.pem")
                .env("SSL_CERT_DIR", "missing-certs");
        },
        "recovery"
        | "slow"
        | "grpc-recovery"
        | "grpc-slow"
        | "grpc-slow-connect"
        | "grpc-reconnect"
        | "grpc-oversized"
        | "grpc-stalled"
        | "grpc-dead-connection" => {
            command.env("OTEL_BLRP_SCHEDULE_DELAY", "50");
        },
        "drop" => {
            command.env("OTEL_METRIC_EXPORT_INTERVAL", "100");
        },
        _ => {},
    }

    command
}
