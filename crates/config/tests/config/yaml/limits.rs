use std::thread;

use super::fixtures::{error_of, load, section_of};

const TOO_DEEP: &str = "YAML nested too deeply";

// Returns a mapping that nests `levels` keys named `k`, ending in `leaf`.
fn nested(levels: usize, leaf: &str) -> String {
    let mut text = String::new();
    for level in 0..levels {
        text.push_str(&" ".repeat(level));
        text.push_str("k:");
        text.push_str(if level + 1 == levels { " " } else { "\n" });
    }

    text + leaf
}

#[test]
fn an_anchor_serves_any_number_of_aliases_but_expansion_is_bounded() {
    let mut text = String::from("d: &d 1\ns:\n");
    for _ in 0..200 {
        text.push_str("  - *d\n");
    }

    assert_eq!(section_of(&text).as_array().map(Vec::len), Some(200));

    let mut bomb = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n");
    for level in 1..10 {
        let alias = format!("*a{}, ", level - 1).repeat(10);
        bomb.push_str(&format!("a{level}: &a{level} [{alias}]\n"));
    }

    assert_eq!(error_of(&bomb).reason, "YAML exceeds the reader's limits");

    // Each pair is under and over one limit: text that aliases repeat, then nodes in one list.
    let texts = |aliases| {
        let text = "x".repeat(1024 * 1024);

        format!("t: &t {text}\ns: [{}]", "*t, ".repeat(aliases))
    };

    let items = |count| format!("s: [{}]", "1, ".repeat(count));
    for (allowed, refused) in [(texts(14), texts(16)), (items(99_000), items(100_000))] {
        assert!(section_of(&allowed).is_array());
        assert_eq!(
            error_of(&refused).reason,
            "YAML exceeds the reader's limits"
        );
    }
}

#[test]
fn yaml_settings_nest_no_deeper_than_toml() {
    assert!(load(&nested(32, "1")).is_ok());
    assert!(load(&nested(31, "[1]")).is_ok());
    // The merge key, its list and the merged mapping are levels only as the text is written.
    assert!(load(&nested(31, "{<<: [{a: 1}]}")).is_ok());

    // Under `levels` keys of their own, the aliases reach 41 levels.
    let indented = |text: String| text.replace('\n', "\n ");
    let aliased = format!(
        "a: &a\n {}\nb:\n {}\n",
        indented(nested(20, "1")),
        indented(nested(20, "*a"))
    );
    for text in [nested(33, "1"), nested(32, "[]"), aliased] {
        let error = error_of(&text);
        assert_eq!(error.reason, TOO_DEEP, "{text}");
        assert!(error.line.is_some(), "{text}");
    }

    // Far deeper text fails before the parser exhausts the stack of a spawned thread.
    let brackets = format!("s: {}{}\n", "[".repeat(10_000), "]".repeat(10_000));
    let braces = format!("s: {}1{}\n", "{a: ".repeat(10_000), "}".repeat(10_000));
    let dashes = format!("s:\n {}1\n", "- ".repeat(10_000));
    for text in [brackets, braces, dashes] {
        let spawned = thread::Builder::new().stack_size(2 * 1024 * 1024);
        let error = spawned.spawn(move || error_of(&text)).unwrap();
        let error = error.join().unwrap();
        assert_eq!(error.reason, TOO_DEEP);
        assert!(error.line.is_some());
    }
}
