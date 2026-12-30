//! The code list document: every registered code with its kind, status, message, and a
//! response template.

use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::{CodeInfo, Kind, registered_codes};

/// Returns a Markdown document that lists every registered code, sorted by code, with a Problem
/// Details response template for each. Call this from a binary that links your error types.
///
/// A template is the default response body: messages with their placeholders, such as
/// `{order_id}`, as written in the source, and no violations. An escaped brace in a derived
/// message appears as a single brace, as in [`CodeInfo`]. `Internal` codes show the kind's common
/// message and no help, as their responses do.
///
/// ```
/// let markdown = kelson_error::docs::error_codes_markdown();
/// assert!(markdown.contains("kelson.validation_failed"));
/// #[cfg(feature = "axum")]
/// assert!(markdown.contains("validation.type"));
/// ```
#[must_use]
pub fn error_codes_markdown() -> String {
    let mut codes = registered_codes();
    codes.sort_by(|a, b| a.code.cmp(b.code));
    codes.dedup_by(|a, b| a.code == b.code);

    let mut out = String::from(
        "# Error codes\n\n| Code | Kind | Default status | Default message | Help |\n|---|---|---|---|---|\n",
    );
    for info in &codes {
        let _ = writeln!(
            out,
            "| `{}` | `{}` | {} | {} | {} |",
            info.code,
            info.kind.as_str(),
            info.status,
            cell(public_message(info)),
            cell(public_help(info)),
        );
    }

    #[cfg(feature = "axum")]
    out.push_str(
        "\nKelson's axum extractors set the message for each rejection. \
         `kelson.invalid_request` can return 400, 415, or 422.\n\n\
         | HTTP | Field code (`errors[].code`) | JSON Pointer when available |\n\
         |---|---|---|\n\
         | 422 | `validation.type` | First type mismatch or object missing a field |\n\n\
         When Serde buffers input, as with `#[serde(flatten)]` or internally tagged enums, \
         the pointer can refer to the enclosing object.\n",
    );

    out.push_str("\n## Response templates\n");
    for info in &codes {
        let body = template(info);
        let text = serde_json::to_string_pretty(&body).unwrap_or_default();
        let _ = write!(out, "\n### `{}`\n\n```json\n{text}\n```\n", info.code);
    }

    out
}

fn public_message(info: &CodeInfo) -> &'static str {
    info.public_message
        .filter(|_| info.kind != Kind::Internal)
        .unwrap_or_else(|| info.kind.default_message())
}

fn public_help(info: &CodeInfo) -> &'static str {
    info.help
        .filter(|_| info.kind != Kind::Internal)
        .unwrap_or("")
}

fn cell(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\r', '\n'], " ")
}

fn template(info: &CodeInfo) -> Value {
    json!({ "detail": public_message(info), "code": info.code })
}
