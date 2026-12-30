//! What pretty and JSON output look like. `probe` emits the events in a process of its own.

use std::{env, fs, io, path::Path, process::Command};

use serde_json::Value;
use tempfile::TempDir;

use super::{
    direct::USER_SPAN_MESSAGE,
    probe::{PROBE, emit},
    support,
};

#[test]
fn pretty_and_json_use_standard_error() {
    // Each output format needs its own global subscriber.
    if let Ok(format) = env::var(PROBE)
        && Path::new("telemetry-probe").is_file()
    {
        emit(&format);

        return;
    }

    let text = capture("pretty").unwrap();
    assert!(text.contains("after update"), "{text}");
    assert!(text.contains("outer value"), "{text}");
    assert!(!text.contains("nested log"), "{text}");
    assert!(!text.contains("filtered"), "{text}");
    assert_eq!(text.matches("direct event").count(), 1, "{text}");
    assert_eq!(text.matches("log bridge").count(), 1, "{text}");
    assert!(text.contains("inside rejected"), "{text}");
    assert!(text.contains("inside allowed"), "{text}");
    assert!(!text.contains("hidden-marker"), "{text}");
    assert_eq!(text.matches("direct_root").count(), 1, "{text}");
    assert!(text.contains("visible-marker"), "{text}");
    assert!(!text.contains("hidden-parent-marker"), "{text}");
    assert!(!text.contains("hidden-contextual-marker"), "{text}");
    assert!(!text.contains("hidden-explicit-marker"), "{text}");

    for block in text
        .split("\n\n")
        .filter(|block| !block.contains(USER_SPAN_MESSAGE))
    {
        assert!(!block.contains("suppressed"), "{block}");
    }

    assert_pretty_scope(&text, "rejected parent", &["shop::visible_outer"], None);
    assert_pretty_scope(&text, "inside child", &["shop::visible_child"], None);
    assert_pretty_scope(&text, "contextual rejected", &["shop::visible_outer"], None);
    assert_pretty_scope(&text, "explicit rejected", &["shop::visible_outer"], None);
    assert_pretty_scope(
        &text,
        "contextual allowed",
        &["shop::direct_nested", "shop::visible_outer"],
        Some("visible-contextual-marker"),
    );
    assert_pretty_scope(
        &text,
        "explicit allowed",
        &["shop::direct_nested", "shop::visible_outer"],
        Some("visible-explicit-marker"),
    );
    assert_pretty_scope(
        &text,
        USER_SPAN_MESSAGE,
        &["kelson::telemetry::export::suppressed"],
        None,
    );
    assert!(text.contains("INFO shop: service ready"), "{text}");
    assert!(!text.contains("below threshold"), "{text}");
    assert!(!text.contains('\x1b'), "{text}");

    let text = capture("json").unwrap();
    let events: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let messages: Vec<_> = events
        .iter()
        .map(|event| event["fields"]["message"].as_str().unwrap())
        .collect();
    assert_eq!(
        messages,
        [
            "started",
            "after scope",
            "enabled",
            "direct event",
            "log bridge",
            "inside rejected",
            "inside allowed",
            "rejected parent",
            "inside child",
            "contextual rejected",
            "explicit rejected",
            "contextual allowed",
            "explicit allowed",
            USER_SPAN_MESSAGE,
            "after drop",
            "after update"
        ]
    );
    let event = |message: &str| support::json_event(&text, message);
    let rejected = event("inside rejected");
    assert!(rejected.get("span").is_none());
    assert!(rejected.get("spans").is_none());
    let allowed = event("inside allowed");
    assert_eq!(allowed["span"]["name"], "direct_root");
    assert_eq!(allowed["span"]["marker"], "visible-marker");
    assert_json_scope(&event("rejected parent"), &["visible_outer"]);
    assert_json_scope(&event("inside child"), &["visible_child"]);
    assert_json_scope(&event("contextual rejected"), &["visible_outer"]);
    assert_json_scope(&event("explicit rejected"), &["visible_outer"]);
    for (message, marker) in [
        ("contextual allowed", "visible-contextual-marker"),
        ("explicit allowed", "visible-explicit-marker"),
    ] {
        let nested = event(message);
        assert_json_scope(&nested, &["visible_outer", "direct_nested"]);
        assert_eq!(nested["span"]["marker"], marker);
        assert_eq!(nested["spans"][1]["marker"], marker);
    }

    assert_json_scope(&event(USER_SPAN_MESSAGE), &["suppressed"]);
    let updated = event("after update");
    assert_eq!(updated["span"]["outer"], "outer value");
    assert!(updated["span"].get("nested").is_none());
    let started = event("started");
    assert_eq!(started["target"], "shop");
    assert_eq!(started["level"], "INFO");
    assert_eq!(started["fields"]["orders"], 3);
    let enabled = event("enabled");
    assert_eq!(enabled["level"], "DEBUG");
    assert_eq!(enabled["target"], "shop::db::pool");
}

fn assert_pretty_scope(text: &str, message: &str, expected: &[&str], marker: Option<&str>) {
    let block = text
        .split("\n\n")
        .find(|block| block.contains(message))
        .unwrap();
    let scope: Vec<_> = block
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("in "))
        .filter_map(|span| span.split_whitespace().next())
        .collect();

    assert_eq!(scope, expected, "{message}");
    if let Some(marker) = marker {
        assert!(block.contains(marker), "{message}: {block}");
    }
}

fn assert_json_scope(event: &Value, expected: &[&str]) {
    assert_eq!(event["span"]["name"].as_str(), expected.last().copied());
    let scope: Vec<_> = event["spans"]
        .as_array()
        .unwrap()
        .iter()
        .map(|span| span["name"].as_str().unwrap())
        .collect();
    assert_eq!(scope, expected);
}

fn capture(format: &str) -> io::Result<String> {
    let dir = TempDir::new()?;
    let stdout = dir.path().join("stdout");
    fs::File::create_new(dir.path().join("telemetry-probe"))?;

    let mut command = Command::new(env::current_exe()?);
    command
        .args([
            "--exact",
            "formats::pretty_and_json_use_standard_error",
            "--nocapture",
        ])
        .env(PROBE, format)
        // Explicit application settings must be independent of the environment.
        .env("RUST_LOG", "off")
        .stdout(fs::File::create(&stdout)?);

    let text = support::run(&mut command, dir.path(), format, || {
        release_after(dir.path(), "after update")
    });
    let harness = fs::read_to_string(stdout)?;
    assert!(!harness.contains("service ready"));
    assert!(!harness.contains("after drop"));

    Ok(text)
}

// Writes `release` once the probe is complete and its standard error holds
// `last`. Returns false, so `run` keeps polling.
fn release_after(directory: &Path, last: &str) -> bool {
    let release = directory.join("release");
    if !release.exists()
        && directory.join("complete").is_file()
        && fs::read_to_string(directory.join("stderr")).is_ok_and(|text| text.contains(last))
    {
        fs::File::create_new(release).unwrap();
    }

    false
}
