//! Key paths: the depth limit, invalid paths and conflicting parent variables.

use std::fs;

use tempfile::TempDir;

use crate::{
    fixtures::MAX_ORDERS_VARIABLE,
    support::{MARKER, assert_redacted, isolated},
};

// Most levels a setting key can have. A file counts table keys and array levels; a default or an
// override counts the dot-separated parts of its key.
const MAX_DEPTH: usize = 32;

#[test]
fn nested_dotted_keys_cannot_exceed_the_file_depth_limit() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    let keys = ["a"; 79].join(".");
    let start = format!("{{{keys} = ").repeat(79);
    let end = "}".repeat(79);
    fs::write(&path, format!("shop = {start}1{end}")).unwrap();
    let config = isolated(&dir);
    let error = config.load().unwrap_err();
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.reason, "TOML nested too deeply");

    // With the section key and the array level, these keys go one level past the limit.
    let keys = ["a"; MAX_DEPTH - 1].join(".");
    fs::write(&path, format!("[[shop]]\n{keys} = 1")).unwrap();
    let error = config.load().unwrap_err();
    assert_eq!(error.key, format!("shop.0.{keys}"));
    assert_eq!(error.reason, "TOML nested too deeply");

    // Without the array level, the same keys reach the limit exactly.
    let boundary = format!("shop = {{{keys} = 1, sibling = 2}}");
    fs::write(path, format!("{boundary}\nports = [\n1, 2, 3\n]")).unwrap();
    config.load().unwrap();
}

#[test]
fn depth_limit_counts_levels_not_the_number_of_keys() {
    let dir = TempDir::new().unwrap();
    // Closing the array must restore the depth for the lines after it.
    let mut lines = "ports = [{ a = 1 }, { a = 2 }]\n[shop]".to_owned();
    for index in 0..=MAX_DEPTH {
        lines.push_str(&format!("\nkey_{index} = 1"));
    }

    fs::write(dir.path().join("kelson.toml"), lines).unwrap();
    isolated(&dir).load().unwrap();
}

#[test]
fn empty_arrays_count_toward_depth_with_or_without_a_header() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    let config = isolated(&dir);

    // The key `b` and the empty array add two levels to the parent keys.
    let parent = ["a"; MAX_DEPTH - 1].join(".");
    for text in [format!("{parent}.b = []"), format!("[{parent}]\nb = []")] {
        fs::write(&path, &text).unwrap();
        let error = config.load().expect_err(&text);
        assert_eq!(error.reason, "TOML nested too deeply", "{text}");
    }

    let parent = ["a"; MAX_DEPTH - 2].join(".");
    for text in [format!("{parent}.b = []"), format!("[{parent}]\nb = []")] {
        fs::write(&path, &text).unwrap();
        config.load().expect(&text);
    }
}

#[test]
fn invalid_paths_and_conflicting_environment_keys_fail_at_load() {
    let dir = TempDir::new().unwrap();
    for config in [isolated(&dir), isolated(&dir).without_files()] {
        let error = config
            .environment([("KELSON__SHOP", "west"), (MAX_ORDERS_VARIABLE, "5")])
            .load()
            .unwrap_err();
        assert_eq!(error.origin, MAX_ORDERS_VARIABLE);
        assert_eq!(error.reason, "conflicting parent variable");
    }

    let deepest = ["field"; MAX_DEPTH].join(".");
    isolated(&dir).default_value(&deepest, 1).load().unwrap();

    for key in ["shop..label", &format!("shop.{deepest}")] {
        let error = isolated(&dir)
            .override_value(key, MARKER)
            .load()
            .unwrap_err();
        assert_eq!(error.key, key);
        assert_eq!(error.reason, "invalid key path");
        assert_redacted(&error);
    }
}

#[test]
fn environment_parent_conflicts_are_checked_through_the_depth_limit() {
    let dir = TempDir::new().unwrap();
    let parent = format!("KELSON__{}", ["A"; MAX_DEPTH].join("__"));
    let child = format!("{parent}__A");
    let child_key = ["a"; MAX_DEPTH + 1].join(".");

    isolated(&dir)
        .environment([(parent.as_str(), "1")])
        .load()
        .unwrap();

    let error = isolated(&dir)
        .environment([(child.as_str(), "2")])
        .load()
        .unwrap_err();
    assert_eq!(error.origin, child);
    assert_eq!(error.key, child_key);
    assert_eq!(error.reason, "invalid key path");

    let error = isolated(&dir)
        .environment([(parent.as_str(), "1"), (child.as_str(), "2")])
        .load()
        .unwrap_err();
    assert_eq!(error.origin, child);
    assert_eq!(error.key, child_key);
    assert_eq!(error.reason, "conflicting parent variable");

    let error = isolated(&dir)
        .environment([("KELSON__A__B", "1"), ("KELSON__A__B__C", "2")])
        .load()
        .unwrap_err();
    assert_eq!(error.origin, "KELSON__A__B__C");
    assert_eq!(error.key, "a.b.c");
    assert_eq!(error.reason, "conflicting parent variable");

    let long_name = format!("KELSON__{}", ["A"; 1_024].join("__"));
    let error = isolated(&dir)
        .environment([(long_name.as_str(), "1")])
        .load()
        .unwrap_err();
    assert_eq!(error.reason, "invalid key path");
}
