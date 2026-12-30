use std::panic::{AssertUnwindSafe, catch_unwind};

use axum::{
    extract::{Request, State},
    http::{HeaderValue, header},
    middleware::Next,
    response::Response,
};
use futures_util::FutureExt;
use kelson_lifecycle::Handle;
use tracing::Instrument;

#[cfg(feature = "opentelemetry")]
use super::trace_context;
use super::{
    dispatch::dispatch,
    panic::{self, Caught},
    request_id::{REQUEST_ID_HEADER, request_id},
    span::{record_status, request_span},
};
use crate::http::{Rendering, health::Health, response};

type Settings = (Handle, bool, Health, Rendering);

pub async fn handle(
    State(settings): State<Settings>,
    mut request: Request,
    next: Next,
) -> Response {
    let mut bytes = [0; 16];
    if getrandom::fill(&mut bytes).is_err() {
        return response::fallback();
    }

    let fallback_id = format!("{:032x}", u128::from_be_bytes(bytes));
    let Some(id) =
        request_id(request.headers()).or_else(|| HeaderValue::from_str(&fallback_id).ok())
    else {
        return response::fallback();
    };

    if request
        .headers_mut()
        .try_insert(REQUEST_ID_HEADER, id.clone())
        .is_err()
    {
        return fallback_with_request_id(id);
    }

    // The parent must be current when the span is created and on every poll.
    #[cfg(feature = "opentelemetry")]
    let parent = trace_context::parent(request.headers());
    let work = respond(settings, request, next, id, fallback_id);
    #[cfg(feature = "opentelemetry")]
    let work = {
        use opentelemetry::context::FutureExt as _;

        work.with_context(parent)
    };

    work.await
}

async fn respond(
    (lifecycle, local_only, health, rendering): Settings,
    mut request: Request,
    next: Next,
    id: HeaderValue,
    trace_id: String,
) -> Response {
    let span = request_span(&request, &id);

    async {
        // Read the trace ID inside the span so an exporter can supply it.
        #[cfg(feature = "opentelemetry")]
        let trace_id = trace_context::current_id().unwrap_or(trace_id);
        let (context, requested) = rendering.request(request.headers(), trace_id);
        if let Some(trace_id) = &context.trace_id {
            span.record("trace_id", trace_id);
        }

        if let Some(requested) = &requested {
            request.extensions_mut().insert(requested.clone());
        }

        let work = dispatch(lifecycle, local_only, health, request, next);
        let (result, closes) = AssertUnwindSafe(context.scope_http(work))
            .catch_unwind()
            .await
            .unwrap_or_else(|payload| (Err(panic::internal(payload)), false));

        // Discarding a response runs application destructors, so writing the
        // request ID shares the recovery of finishing the response.
        let mut response = catch_unwind(AssertUnwindSafe(|| {
            let mut response = response::finish(result, &context, requested.as_ref());
            if response
                .headers_mut()
                .try_insert(REQUEST_ID_HEADER, id.clone())
                .is_err()
            {
                drop(response);

                return fallback_with_request_id(id.clone());
            }

            response
        }))
        .unwrap_or_else(|payload| {
            let _payload = Caught::new(payload);

            fallback_with_request_id(id)
        });

        // Added to the finished response, where hyper would add its own `Connection`, so it
        // needs no room among the header names that finishing counts.
        if closes {
            let _ = response
                .headers_mut()
                .try_insert(header::CONNECTION, HeaderValue::from_static("close"));
        }

        record_status(&span, response.status());

        response
    }
    .instrument(span.clone())
    .await
}

fn fallback_with_request_id(id: HeaderValue) -> Response {
    let mut response = response::fallback();
    let _ = response.headers_mut().try_insert(REQUEST_ID_HEADER, id);

    response
}
