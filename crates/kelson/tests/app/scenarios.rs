//! Builds the child process runtime and runs the requested scenario.

use std::{env, fs, path::Path};

use tokio::time;

#[cfg(feature = "otlp-grpc")]
use crate::export::check_otlp_grpc;
#[cfg(feature = "otlp")]
use crate::export::{
    check_failed_export, check_otlp_globals, check_otlp_headers, check_own_globals,
};
use crate::{
    background::check_background,
    background_start::check_background_start,
    budget::{check_budget, near_clock_limit, validation_budget},
    configuration::{
        check_configure, check_inputs, check_registration, check_warnings, log_events,
    },
    discard::{discard_preparation, discard_unused_run, rebind_discarded_listener},
    layers::check_layers,
    outcomes::{
        check_default_timeout, check_drop, check_idle, check_multiple, check_occupied,
        check_retained_context, check_unregistered,
    },
    preparation::check_preparation,
    probe::{LIMIT, PROBE},
    requests::{debug_request, request_on_thread_exit},
    rust_log::{
        log_with_a_default, log_with_a_name, log_with_an_override, log_with_replaced_environment,
    },
    service::check_service,
    telemetry_settings::{check_endpoint, check_invalid, check_invalid_telemetry},
};
#[cfg(unix)]
use crate::{
    budget::fill_stderr,
    discard::discard_settings,
    probe::BLOCKED_STDERR,
    termination::{busy_pool, cancel_startup, external_signals, force_during_flush},
};
#[cfg(feature = "http")]
use crate::{
    listener::{check_listener, serve_routes},
    prepared_listener::prepared_listener,
};

#[test]
fn service_process() {
    use tokio::runtime::Builder;

    if let Ok(case) = env::var(PROBE)
        && Path::new("probe").is_file()
    {
        #[cfg(unix)]
        if env::var_os(BLOCKED_STDERR).is_some() {
            use std::{io::Write, panic};
            let diagnostics = fs::OpenOptions::new().append(true).open("stderr").unwrap();
            panic::set_hook(Box::new(move |info| {
                let _ = writeln!(&diagnostics, "{info}");
            }));
        }

        let mut runtime = Builder::new_current_thread();
        if matches!(case.as_str(), "busy-pool" | "busy-pool-paused") {
            runtime
                .max_blocking_threads(1)
                .start_paused(case == "busy-pool-paused");
        }

        if is_budget_case(&case) {
            runtime.start_paused(true);
        }

        if case == "otlp-budget" {
            runtime.max_blocking_threads(1);
        }

        runtime
            .enable_all()
            .build()
            .unwrap()
            .block_on(run_case(&case));
        fs::write("done", []).unwrap();
    }
}

// Runs the scenario a child process was started for.
async fn run_case(case: &str) {
    if case.starts_with("prepare-") {
        time::pause();
    }

    match case {
        "spawn-ready"
        | "spawn-prepare-error"
        | "spawn-stop"
        | "spawn-early-error"
        | "spawn-cleanup-order"
        | "spawn-stop-stuck" => check_background_start(case).await,
        _ if case.starts_with("spawn-") => check_background(case).await,
        "prepare-discard-overflow" | "prepare-discard-flush" => discard_preparation(case).await,
        "prepare-run-drop" => discard_unused_run().await,
        "prepare-payload-rebind" => rebind_discarded_listener().await,
        #[cfg(unix)]
        "prepare-settings-error" | "prepare-settings-stop" => {
            discard_settings(case == "prepare-settings-stop").await;
        },
        #[cfg(feature = "http")]
        "prepare-connect" | "prepare-idle" | "prepare-busy" | "prepare-rebind" => {
            prepared_listener(case).await;
        },
        _ if case.starts_with("prepare-") => check_preparation(case).await,
        "debug-request" => debug_request(),
        "thread-exit" => request_on_thread_exit(),
        "validation-budget" => validation_budget(LIMIT).await,
        #[cfg(unix)]
        "full-stderr" | "late-stderr" => fill_stderr(case == "late-stderr").await,
        _ if is_budget_case(case) => check_budget(case).await,
        #[cfg(unix)]
        "external-one" | "external-two" => external_signals(case == "external-two").await,
        #[cfg(unix)]
        "force-flush" => force_during_flush().await,
        #[cfg(unix)]
        "busy-pool" | "busy-pool-paused" => busy_pool().await,
        #[cfg(feature = "http")]
        "http-config" | "http-bind" => check_listener(case).await,
        #[cfg(feature = "http")]
        "http-serve" => serve_routes().await,
        "inputs" => check_inputs().await,
        "configure" => check_configure().await,
        "registration" => check_registration().await,
        #[cfg(unix)]
        "starting" | "starting-force" => cancel_startup(case == "starting-force").await,
        "overflow" | "flush-overflow" => near_clock_limit(case).await,
        "retain" => check_retained_context().await,
        "multiple" => check_multiple().await,
        "unregistered" => check_unregistered().await,
        "invalid" => check_invalid().await,
        "invalid-telemetry" => check_invalid_telemetry().await,
        "occupied" => check_occupied().await,
        "endpoint" => check_endpoint().await,
        "idle" => check_idle().await,
        "drop" => check_drop().await,
        "default-timeout" => check_default_timeout().await,
        #[cfg(feature = "otlp")]
        "export-fail" => check_failed_export().await,
        #[cfg(feature = "otlp")]
        "otlp-headers" => check_otlp_headers().await,
        #[cfg(feature = "otlp")]
        "otlp-globals" => check_otlp_globals().await,
        #[cfg(feature = "otlp")]
        "own-globals" => check_own_globals().await,
        #[cfg(feature = "otlp-grpc")]
        "otlp-grpc" => check_otlp_grpc().await,
        "warnings" => check_warnings().await,
        "log" => log_events().await,
        "log-default" => log_with_a_default().await,
        "log-named" => log_with_a_name().await,
        "log-override" => log_with_an_override().await,
        "log-replaced-environment" => log_with_replaced_environment().await,
        "layers" => check_layers().await,
        _ => check_service(case).await,
    }
}

// Returns whether `case` is a shutdown budget scenario whose runtime starts paused.
fn is_budget_case(case: &str) -> bool {
    matches!(
        case,
        "validation-budget"
            | "zero"
            | "zero-budget"
            | "tie-budget"
            | "budget-overflow"
            | "delay-budget"
            | "reap-budget"
            | "shared-budget"
            | "otlp-budget"
            | "stderr-budget"
            | "short-stderr-budget"
    )
}
