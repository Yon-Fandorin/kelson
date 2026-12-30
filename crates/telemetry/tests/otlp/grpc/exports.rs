//! What arrives at a collector that answers, and how a failed export is reported.

use super::collector::{bodies, capture};
use crate::{assertions::UNENCRYPTED, support::json_event};

#[test]
fn send_every_signal_over_grpc_with_headers() {
    let received = capture("grpc-headers");

    assert_eq!(bodies(&received), ["paid"]);
    assert_eq!(received.spans, ["order"]);
    assert!(received.metrics.iter().any(|name| name == "orders"));
    for signal in ["traces", "metrics", "logs"] {
        let (_, metadata) = received
            .requests
            .iter()
            .find(|(name, _)| *name == signal)
            .unwrap();
        assert_eq!(
            metadata.get("authorization").unwrap(),
            "Bearer secret-marker%20as-written",
            "{signal}"
        );
        assert_eq!(metadata.get("x-tenant").unwrap(), "shop", "{signal}");
        let agent = metadata.get("user-agent").unwrap().to_str().unwrap();
        assert!(agent.starts_with("shop-secret-marker tonic/"), "{agent}");
    }

    // The probe logs every level, including the transport's own events.
    assert!(received.stderr.contains("TRACE"), "{}", received.stderr);
    let transport = r#""target":"h2"#;
    assert!(received.stderr.contains(transport), "{}", received.stderr);
    assert!(
        !received.stderr.contains("secret-marker"),
        "{}",
        received.stderr
    );
    assert!(
        !received.stderr.contains(UNENCRYPTED),
        "{}",
        received.stderr
    );
}

#[test]
fn send_what_the_globals_record_over_grpc() {
    let received = capture("grpc-global");

    let mut spans = received.spans;
    spans.sort_unstable();
    assert_eq!(
        spans,
        ["checkout", "continued", "query", "row", "standalone"]
    );
    assert!(received.metrics.iter().any(|name| name == "library.calls"));
}

#[test]
fn send_what_remains_after_the_app_runtime_ends() {
    let received = capture("grpc-runtime-ended");

    assert_eq!(
        bodies(&received),
        ["during the app runtime", "after the app runtime"]
    );
}

#[test]
fn report_a_grpc_outage_once_and_resume_after_recovery() {
    let received = capture("grpc-recovery");

    // The collector refuses two batches in a row, which is one failure to report.
    for (message, level) in [
        ("OTLP gRPC export failed", "WARN"),
        ("OTLP gRPC export recovered", "INFO"),
    ] {
        assert_eq!(received.stderr.matches(message).count(), 1, "{message}");
        let event = json_event(&received.stderr, message);
        assert_eq!(event["level"], level, "{message}");
        assert_eq!(event["target"], "kelson::telemetry::export", "{message}");
        assert_eq!(event["fields"]["signal"], "logs", "{message}");
    }

    let failure = json_event(&received.stderr, "OTLP gRPC export failed");
    let error = failure["fields"]["error"].as_str().unwrap();
    assert!(error.contains("Unauthenticated"), "{error}");
    assert!(
        !received.stderr.contains("secret-marker"),
        "{}",
        received.stderr
    );
}

#[test]
fn bound_a_grpc_export_by_its_timeout() {
    let received = capture("grpc-slow");

    let failure = json_event(&received.stderr, "OTLP gRPC export failed");
    assert_eq!(failure["fields"]["signal"], "logs");
    // Every level is on, and connecting for the first batch emits transport events before
    // the second is sent. One that leaked into the export would show here.
    assert_eq!(bodies(&received), ["first batch", "next batch"]);
}

#[cfg(target_os = "linux")]
#[test]
fn give_a_grpc_request_its_full_timeout_after_a_slow_connection() {
    let received = capture("grpc-slow-connect");
    assert_eq!(bodies(&received), ["first batch"]);
    assert!(
        !received.stderr.contains("OTLP gRPC export failed"),
        "{}",
        received.stderr
    );
}

#[cfg(target_os = "linux")]
#[test]
fn deliver_the_next_batch_after_a_grpc_connection_timeout() {
    let received = capture("grpc-reconnect");
    assert_eq!(bodies(&received), ["next batch"], "{}", received.stderr);
    for message in ["OTLP gRPC export failed", "OTLP gRPC export recovered"] {
        assert_eq!(
            json_event(&received.stderr, message)["fields"]["signal"],
            "logs"
        );
    }
}

#[test]
fn time_out_a_grpc_response_without_trailers() {
    let received = capture("grpc-stalled");
    assert_eq!(bodies(&received), ["first batch", "next batch"]);
    let failure = json_event(&received.stderr, "OTLP gRPC export failed");
    let error = failure["fields"]["error"].as_str().unwrap();
    assert!(error.contains("DeadlineExceeded after 6s"), "{error}");
    for message in ["OTLP gRPC export failed", "OTLP gRPC export recovered"] {
        assert_eq!(received.stderr.matches(message).count(), 1, "{message}");
        assert_eq!(
            json_event(&received.stderr, message)["fields"]["signal"],
            "logs"
        );
    }
}

#[test]
fn give_a_retry_its_own_request_timeout() {
    let received = capture("grpc-retry");
    assert_eq!(bodies(&received), ["paid", "paid"]);
    assert!(!received.stderr.contains("OTLP gRPC export failed"));
}

#[test]
fn reject_a_grpc_response_over_the_size_limit() {
    let received = capture("grpc-oversized");

    let failure = json_event(&received.stderr, "OTLP gRPC export failed");
    let error = failure["fields"]["error"].as_str().unwrap();
    assert!(error.contains("OutOfRange"), "{error}");
    assert!(received.stderr.contains("OTLP gRPC export recovered"));
}
