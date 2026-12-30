//! JSON-RPC error objects for kelson errors. See [`crate::RemoteError`] for decoding.

use kelson_error::{Error, RenderContext, Rendered, Renderer, ResponseField};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A JSON-RPC 2.0 error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcError {
    /// A gRPC code number for application errors or a standard JSON-RPC code.
    pub code: i64,
    /// Short description. Application errors use the rendered detail.
    pub message: String,
    /// Extra data, including Kelson extension fields. Deserializing this
    /// struct directly treats both a missing field and JSON null as `None`.
    /// [`crate::decode`] preserves an explicit null.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl JsonRpcError {
    /// Renders an application error with its kind's gRPC number and translated detail.
    /// Use [`crate::ProtocolError`] for standard failures such as an unknown method.
    ///
    /// ```
    /// use kelson_jsonrpc::{JsonRpcError, error::{Error, Kind, RenderContext, Renderer}};
    ///
    /// let error = Error::new(Kind::NotFound, "order.not_found")
    ///     .with_public_message("order 99 not found");
    /// let rpc = JsonRpcError::render(&Renderer::new(), &error, &RenderContext::new());
    /// assert_eq!(rpc.code, 5);
    /// assert_eq!(rpc.message, "order 99 not found");
    /// assert_eq!(rpc.data.unwrap()["code"], "order.not_found");
    /// ```
    #[must_use]
    pub fn render(renderer: &Renderer, error: &Error, context: &RenderContext) -> Self {
        Self::from_rendered(renderer, &renderer.render(error, context))
    }

    /// Builds an error object from an already rendered error.
    ///
    /// A custom body set with [`Renderer::with_body`] supplies all of `data`, even when it
    /// returns JSON null. Otherwise `data` contains the application code, any field violations
    /// and retry hint, and the optional fields selected with [`Renderer::include`].
    /// The retry hint rounds up to whole milliseconds and saturates at [`u64::MAX`].
    #[must_use]
    pub fn from_rendered(renderer: &Renderer, rendered: &Rendered) -> Self {
        let (body, fields) = renderer.__body_and_fields(rendered);

        Self {
            code: i64::from(rendered.kind.grpc_code()),
            message: rendered.detail.clone(),
            data: Some(body.unwrap_or_else(|| default_data(rendered, fields))),
        }
    }
}

fn default_data(rendered: &Rendered, fields: &[ResponseField]) -> Value {
    let has = |field| fields.contains(&field);
    let mut data = Map::new();
    data.insert("code".to_owned(), Value::String(rendered.code.clone()));

    if has(ResponseField::Kind) {
        data.insert(
            "kind".to_owned(),
            Value::String(rendered.kind.as_str().to_owned()),
        );
    }

    if let Some(help) = rendered.help.as_ref().filter(|_| has(ResponseField::Help)) {
        data.insert("help".to_owned(), Value::String(help.clone()));
    }

    let include_args = has(ResponseField::Args) && !rendered.args.is_empty();
    if include_args && let Ok(args) = serde_json::to_value(&rendered.args) {
        data.insert("args".to_owned(), args);
    }

    if let Some(violations) = &rendered.violations
        && let Ok(errors) = serde_json::to_value(violations)
    {
        data.insert("errors".to_owned(), errors);
    }

    if let Some(after) = rendered.retry_after {
        // Never tell a client to retry before the requested delay.
        let millis = u64::try_from(after.as_nanos().div_ceil(1_000_000)).unwrap_or(u64::MAX);
        data.insert("retry_after_ms".to_owned(), Value::from(millis));
    }

    if let Some(trace_id) = rendered
        .trace_id
        .as_ref()
        .filter(|_| has(ResponseField::TraceId))
    {
        data.insert("trace_id".to_owned(), Value::String(trace_id.clone()));
    }

    Value::Object(data)
}
