use std::{cell::Cell, fmt, sync::Barrier, thread};

use axum::response::IntoResponse;
use kelson_error::{Error as ResponseError, Kind, RenderContext, Renderer, axum};
use kelson_telemetry::{Config, opentelemetry::Context};
use tracing::{Event, Level, callsite::Callsite, field, subscriber};
use tracing_core::metadata::Kind as MetadataKind;
use tracing_log::log;
use tracing_subscriber::Registry;

use super::steps::{init, report};

pub const REPORTING_WORKERS: usize = 2;

pub const REPORTS_PER_WORKER: usize = 100;

pub fn emit_responses(config: Config) {
    let handle = init(config).unwrap();
    let missing = || ResponseError::new(Kind::NotFound, "shop.hidden");
    tracing::info_span!("request").in_scope(|| {
        let response = missing().into_response();
        assert_eq!(response.status(), 404);
    });

    handle.set_level("off").unwrap();
    report(missing(), "http");
    report(ResponseError::new(Kind::Internal, "shop.hidden"), "http");
    report(ResponseError::new(Kind::Unavailable, "shop.hidden"), "wire");

    handle.set_level("debug,kelson::error=off").unwrap();
    assert!(handle.set_level("bad").is_err());
    report(missing(), "wire");
    report(ResponseError::new(Kind::Unavailable, "shop.hidden"), "wire");

    handle.set_level("info,kelson::error=debug").unwrap();
    report(ResponseError::new(Kind::NotFound, "shop.visible"), "http");
    let record = log::Record::builder()
        .target("kelson::error")
        .level(log::Level::Info)
        .args(format_args!("bridge"))
        .build();
    tracing_log::format_trace(&record).unwrap();

    handle.shutdown().unwrap();
    report(ResponseError::new(Kind::NotFound, "shop.stopped"), "http");

    // Only the counter could still want this event, and it stopped with the export.
    handle.set_level("off").unwrap();
    let evaluated = Cell::new(false);
    tracing::debug!(
        target: "kelson::error",
        {
            error.code = {
                evaluated.set(true);
                "shop.stopped"
            },
            error.kind = "not_found",
            transport = "http",
        },
        "report after shutdown"
    );
    assert!(!evaluated.get());
}

pub fn emit_response_fields(config: Config) {
    let handle = init(config.level("off")).unwrap();
    // An invalid status emits a diagnostic on the same target.
    let invalid = ResponseError::from_kind(Kind::NotFound).with_status(200);
    let _rendered = Renderer::new().render(&invalid, &RenderContext::new());

    subscriber::with_default(Registry::default(), || {
        report(ResponseError::from_kind(Kind::NotFound), "local");
    });
    {
        let _guard = Context::enter_telemetry_suppressed_scope();
        report(ResponseError::from_kind(Kind::NotFound), "suppressed");
    }

    macro_rules! malformed {
        ($($fields:tt)*) => {
            tracing::debug!(target: "kelson::error", { $($fields)* }, "malformed")
        };
    }

    malformed!(error.code = "bad", error.kind = "other");
    malformed!(error.code = "", error.kind = "other", transport = "http");
    malformed!(error.code = "bad", error.kind = 5, transport = "http");
    malformed!(error.code = %"bad", error.kind = "other", transport = "http");
    malformed!(error.code = "bad", error.kind = "other", transport = ?"http");
    malformed!(
        error.code = "bad",
        error.kind = "other",
        transport = field::Empty
    );
    malformed!(
        error.code = "bad",
        error.kind = "other",
        transport = "http",
        transport = field::Empty
    );
    tracing::debug!(
        target: "kelson::error::extra",
        { error.code = "bad", error.kind = "other", transport = "http" }, "other"
    );
    drop(tracing::debug_span!(
        target: "kelson::error", "diagnostic",
        error.code = "bad", error.kind = "other", transport = "http"
    ));
    emit_duplicate_value();

    // Field evaluation may emit its own report. The hidden message must
    // never be formatted, even when the counter needs the other fields.
    tracing::info_span!("request").in_scope(|| {
        tracing::debug!(
            target: "kelson::error",
            {
                error.code = "shop.missing",
                error.kind = "not_found",
                transport = {
                    report(ResponseError::from_kind(Kind::NotFound), "http");
                    "wire"
                },
                extra = "private",
            },
            "{}", fmt::from_fn(|_| panic!("formatted a hidden message"))
        );
    });

    handle.shutdown().unwrap();
}

fn emit_duplicate_value() {
    // An explicit ValueSet can repeat a field declared just once.
    let site = tracing::callsite!(
        name: "duplicate",
        kind: MetadataKind::EVENT,
        target: "kelson::error",
        level: Level::DEBUG,
        fields: error.code, error.kind, transport
    );
    let fields = site.metadata().fields();
    let code = fields.field("error.code").unwrap();
    let kind = fields.field("error.kind").unwrap();
    let transport = fields.field("transport").unwrap();

    Event::dispatch(
        site.metadata(),
        &fields.value_set(&[
            (&code, Some(&"bad" as &dyn field::Value)),
            (&kind, Some(&"other")),
            (&transport, Some(&"http")),
            (&transport, Some(&"wire")),
        ]),
    );
}

pub fn report_concurrently(config: Config) {
    let handle = init(config).unwrap();
    let start = Barrier::new(REPORTING_WORKERS + 1);
    thread::scope(|scope| {
        for _ in 0..REPORTING_WORKERS {
            scope.spawn(|| {
                start.wait();
                for _ in 0..REPORTS_PER_WORKER {
                    report(ResponseError::from_kind(Kind::NotFound), "http");
                }
            });
        }

        start.wait();
        for _ in 0..REPORTS_PER_WORKER {
            handle.set_level("off").unwrap();
            handle.set_level("info,kelson::error=debug").unwrap();
        }
    });

    handle.shutdown().unwrap();
}
