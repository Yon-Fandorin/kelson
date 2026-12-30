use axum::{
    extract::{MatchedPath, Request},
    http::{HeaderValue, StatusCode},
};
use tracing::{Span, field};

// Methods recognized by the OpenTelemetry HTTP conventions (RFC 9110, PATCH and QUERY).
const KNOWN_METHODS: [&str; 10] = [
    "CONNECT", "DELETE", "GET", "HEAD", "OPTIONS", "PATCH", "POST", "PUT", "QUERY", "TRACE",
];

// Creates the request span. The handler records the trace ID and status later.
pub fn request_span(request: &Request, id: &HeaderValue) -> Span {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let method = request.method().as_str();
    let known = KNOWN_METHODS.contains(&method).then_some(method);

    tracing::info_span!(
        target: "kelson_http::http",
        "http.request",
        otel.name = span_name(known, route).as_str(),
        otel.kind = "server",
        otel.status_code = field::Empty,
        http.request.method = known.unwrap_or("_OTHER"),
        http.request.method_original = known.is_none().then_some(method),
        http.route = route,
        http.response.status_code = field::Empty,
        error.type = field::Empty,
        request.id = id.to_str().ok(),
        trace_id = field::Empty,
    )
}

// Records the response status and marks server errors on the request span.
pub fn record_status(span: &Span, status: StatusCode) {
    // The HTTP conventions make the status code an integer. Record it as `i64`, because
    // `tracing-opentelemetry` exports an unsigned integer as a string.
    span.record("http.response.status_code", i64::from(status.as_u16()));
    // A 4xx is the client's error, so it gives a server span no error status or `error.type`.
    if status.is_server_error() {
        span.record("otel.status_code", "ERROR");
        span.record("error.type", status.as_str());
    }
}

// Returns the name of a request span in exported traces. `method` is `None` if the HTTP
// conventions do not know it.
fn span_name(method: Option<&str>, route: Option<&str>) -> String {
    let method = method.unwrap_or("HTTP");

    match route {
        Some(route) => format!("{method} {route}"),
        None => method.to_owned(),
    }
}
