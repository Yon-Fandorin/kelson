use std::env;

use crate::Error;

const MAX_BATCH_ITEMS: u32 = 1_000_000;

pub fn check() -> Result<(), Error> {
    // The SDK merges these credentials even with an explicit endpoint.
    for variable in [
        "OTEL_EXPORTER_OTLP_HEADERS",
        "OTEL_EXPORTER_OTLP_TRACES_HEADERS",
        "OTEL_EXPORTER_OTLP_LOGS_HEADERS",
        "OTEL_EXPORTER_OTLP_METRICS_HEADERS",
    ] {
        if env::var_os(variable).is_some_and(|value| !value.is_empty()) {
            return Err(Error::OtlpEnvironment { variable });
        }
    }

    if env::var("OTEL_SDK_DISABLED").is_ok_and(|v| v.trim().eq_ignore_ascii_case("true")) {
        return Err(Error::OtlpEnvironment {
            variable: "OTEL_SDK_DISABLED",
        });
    }

    // Batch queues allocate eagerly. Reject zero-sized batches and avoid
    // unbounded allocations or busy loops from deployment settings.
    for variable in [
        "OTEL_BSP_MAX_QUEUE_SIZE",
        "OTEL_BSP_MAX_EXPORT_BATCH_SIZE",
        "OTEL_BLRP_MAX_QUEUE_SIZE",
        "OTEL_BLRP_MAX_EXPORT_BATCH_SIZE",
    ] {
        check_limit(variable, MAX_BATCH_ITEMS)?;
    }

    for variable in [
        "OTEL_BSP_SCHEDULE_DELAY",
        "OTEL_BLRP_SCHEDULE_DELAY",
        "OTEL_METRIC_EXPORT_INTERVAL",
    ] {
        check_limit(variable, u32::MAX)?;
    }

    Ok(())
}

fn check_limit(variable: &'static str, max: u32) -> Result<(), Error> {
    let Some(value) = env::var_os(variable).filter(|value| !value.is_empty()) else {
        return Ok(());
    };

    let limit = value.to_str().and_then(|v| v.parse::<u32>().ok());

    match limit {
        Some(n) if (1..=max).contains(&n) => Ok(()),
        _ => Err(Error::OtlpEnvironment { variable }),
    }
}
