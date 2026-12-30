use kelson_telemetry::{Config, Format, OtlpConfig, OtlpProtocol};

use super::{
    export::{
        give_up_on_collector, outlive_app_runtime, send_batches, send_to_dead_connection,
        send_while_connecting,
    },
    globals::{
        install_over_an_own_propagator, install_without_a_collector, record_through_globals,
        send_from_a_request,
    },
    http::send_requests,
    layers::{emit_under_app_layers, panic_in_an_app_layer},
    meters::{record_after_drop, release_callback, stall_callback},
    responses::{emit_response_fields, emit_responses, report_concurrently},
    settings::{
        check_setup_causes, install_remote, reject_environment, reject_too_many_headers,
        send_with_headers,
    },
    signals::{emit_signals, emit_under_remote_parent, warn_from_transport_targets},
    spans::{
        close_under_other_subscribers, exercise_suppressed_span, link_opposing_spans, link_spans,
    },
    steps::init,
    teardown::log_during_teardown,
};

pub fn emit(case: &str, origin: &str) {
    // The other cases keep the default ratio.
    let mut settings = OtlpConfig::new("shop", origin);
    if matches!(
        case,
        "unsampled" | "responses" | "sampled-remote-parent" | "opposing-links" | "global-unsampled"
    ) {
        settings = settings.trace_sample_ratio(0.0);
    }

    if case.starts_with("grpc-") {
        settings = settings.protocol(OtlpProtocol::Grpc);
    }

    if matches!(case, "headers" | "grpc-headers") {
        settings = settings
            .header("authorization", "Bearer secret-marker%20as-written")
            .header("User-Agent", "shop-secret-marker")
            .header("x-tenant", "shop");
    }

    let config = Config::default().format(Format::Json).otlp(settings);
    if let Some((variable, _)) = case
        .strip_prefix("env:")
        .and_then(|setting| setting.split_once('='))
    {
        return reject_environment(config, variable);
    }

    match case {
        "sampled" | "unsampled" => emit_signals(config),
        "sampled-remote-parent" => emit_under_remote_parent(config, true),
        "unsampled-remote-parent" => emit_under_remote_parent(config, false),
        "transport-targets" => warn_from_transport_targets(config),
        "global" | "global-unsampled" | "grpc-global" => record_through_globals(config),
        "global-without-collector" => install_without_a_collector(),
        "global-request" => send_from_a_request(config),
        "global-own-propagator" => install_over_an_own_propagator(config),
        "responses" => emit_responses(config),
        "http-requests" => send_requests(config),
        "fields" => emit_response_fields(config),
        "parallel" => report_concurrently(config),
        "teardown" => log_during_teardown(config),
        "app-layers" => emit_under_app_layers(config),
        "app-layer-panic" => panic_in_an_app_layer(config),
        "scoped" => close_under_other_subscribers(config),
        "links" => link_spans(config),
        "opposing-links" => link_opposing_spans(config),
        "suppressed-span" => exercise_suppressed_span(config),
        "recovery" | "slow" | "grpc-recovery" | "grpc-slow" => {
            send_batches(
                config,
                "trace",
                matches!(case, "recovery" | "grpc-recovery"),
            );
        },
        // At trace level the frames of a 5 MiB response fill the standard error queue,
        // which then drops the report that the test reads.
        "grpc-oversized" | "grpc-stalled" => send_batches(config, "info", false),
        "drop" => record_after_drop(config),
        "callback" => release_callback(config),
        "headers" | "grpc-headers" | "grpc-retry" => send_with_headers(config),
        "https-without-roots" => check_setup_causes(),
        "too-many-headers" => reject_too_many_headers(origin),
        "truncated-refusal" | "empty-environment" | "http-without-roots" => {
            let handle = init(config.level("debug")).unwrap();
            tracing::info!("one batch");
            handle.shutdown().unwrap();
        },
        "grpc-runtime-ended" => outlive_app_runtime(config),
        "grpc-stalled-tls" => give_up_on_collector(config),
        "grpc-slow-connect" | "grpc-reconnect" => {
            send_while_connecting(config, case == "grpc-reconnect");
        },
        "grpc-dead-connection" => send_to_dead_connection(config),
        "plaintext-remote" | "plaintext-remote-without-headers" | "https-remote" => {
            install_remote(case);
        },
        "stalled" => stall_callback(config),
        other => panic!("unknown probe {other}"),
    }
}
