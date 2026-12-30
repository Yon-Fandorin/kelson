//! The code list document.

#![cfg(feature = "derive")]

use kelson_error::{Error, RenderContext, Renderer, docs::error_codes_markdown};
use serde_json::Value;

#[derive(Debug, kelson_error::Error)]
enum DocsError {
    #[error(NotFound, "item {id} not found", help = "check the id")]
    Missing { id: String },

    #[error(
        Internal,
        "secret path {path}",
        message = "never shown",
        help = "never shown"
    )]
    Broken { path: String },

    #[error(
        PermissionDenied,
        "policy {policy} denied {id}",
        message = "cannot cancel {id}"
    )]
    Denied {
        id: String,
        #[error(skip)]
        policy: String,
    },

    #[error(
        NotFound,
        "left\\|right\r\rnext\nlast",
        code = "docs.escaped",
        help = "a|b\\|c\rend"
    )]
    Escaped,
}

#[test]
fn response_templates_match_default_http_bodies() {
    let markdown = error_codes_markdown();
    assert!(markdown.contains("check the id"));
    assert!(!markdown.contains("never shown"));
    assert!(!markdown.contains("secret path"));
    // The log message can name fields that stay private.
    assert!(!markdown.contains("policy {policy}"));

    let renderer = Renderer::new();
    for error in [
        Error::from(DocsError::Missing { id: "{id}".into() }),
        Error::from(DocsError::Broken {
            path: "private".into(),
        }),
        Error::from(DocsError::Denied {
            id: "{id}".into(),
            policy: "private".into(),
        }),
    ] {
        let heading = format!("### `{}`\n\n```json\n", error.code());
        let (_, section) = markdown.split_once(&heading).unwrap();
        let (json, _) = section.split_once("\n```").unwrap();
        let template: Value = serde_json::from_str(json).unwrap();
        let rendered = renderer.render(&error, &RenderContext::new());
        assert_eq!(template, renderer.http_body(&rendered));
    }
}

#[test]
fn rows_are_sorted_by_code() {
    let markdown = error_codes_markdown();
    let (table, _) = markdown.split_once("\n## Response templates\n").unwrap();
    let codes: Vec<&str> = table
        .lines()
        .filter_map(|line| Some(line.strip_prefix("| `")?.split_once('`')?.0))
        .collect();

    assert!(codes.contains(&"docs.escaped"), "{codes:?}");
    assert!(codes.is_sorted(), "{codes:?}");
}

#[test]
fn rows_show_the_overridden_status() {
    let markdown = error_codes_markdown();
    let row = "| `kelson.payload_too_large` | `invalid_argument` | 413 |";
    assert!(
        markdown.lines().any(|line| line.starts_with(row)),
        "{markdown}"
    );
}

#[test]
fn table_cells_escape_text_and_json_preserves_it() {
    let markdown = error_codes_markdown();
    let (table, templates) = markdown.split_once("\n## Response templates\n").unwrap();
    let row = table
        .lines()
        .find(|line| line.starts_with("| `docs.escaped` |"))
        .unwrap();
    assert_eq!(
        row,
        r"| `docs.escaped` | `not_found` | 404 | left\\\|right  next last | a\|b\\\|c end |"
    );

    let error = Error::from(DocsError::Escaped);
    let heading = format!("### `{}`\n\n```json\n", error.code());
    let (_, section) = templates.split_once(&heading).unwrap();
    let (json, _) = section.split_once("\n```").unwrap();
    let template: Value = serde_json::from_str(json).unwrap();
    assert_eq!(template["detail"], "left\\|right\r\rnext\nlast");
}
