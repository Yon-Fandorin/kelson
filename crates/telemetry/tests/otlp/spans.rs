//! Spans that close, link and record in unusual places.

use super::{assertions::messages, collector::capture, support::json_event};

#[test]
fn close_children_under_temporary_subscribers() {
    let data = capture("scoped");
    assert_eq!(data.spans.len(), 3);
    let parent = data.spans.iter().find(|s| s.name == "parent").unwrap();
    for name in ["first", "second"] {
        let child = data.spans.iter().find(|s| s.name == name).unwrap();
        assert_eq!(child.parent_span_id, parent.span_id);
        assert!(child.status.as_ref().is_none_or(|status| status.code == 0));
    }
}

#[test]
fn recursive_fields_and_opposing_links_finish() {
    let data = capture("links");
    assert!(data.stderr.contains("local recursive field"));
    assert!(data.logs.is_empty());
    assert_eq!(data.spans.len(), 2);
    for span in &data.spans {
        let other = data
            .spans
            .iter()
            .find(|s| s.span_id != span.span_id)
            .unwrap();
        assert!(span.events.is_empty());
        assert_eq!(span.links.len(), 1);
        assert_eq!(span.links[0].span_id, other.span_id);
    }

    let left = data.spans.iter().find(|s| s.name == "left").unwrap();
    assert!(left.attributes.iter().any(|a| a.key == "outer"));
    assert!(!left.attributes.iter().any(|a| a.key == "nested"));
}

#[test]
fn links_in_opposite_directions_do_not_deadlock() {
    // A deadlock keeps the probe running until `capture` times out.
    capture("opposing-links");
}

#[test]
fn hide_only_the_internal_suppressed_span() {
    let data = capture("suppressed-span");

    let internal = json_event(&data.stderr, "with internal suppressed parent");
    assert_eq!(internal["span"]["name"], "visible_outer");
    assert_eq!(internal["span"]["outer"], "outer value");
    assert!(
        internal["spans"]
            .as_array()
            .unwrap()
            .iter()
            .all(|span| span["name"] != "suppressed")
    );

    let user = json_event(&data.stderr, "inside user suppressed span");
    assert_eq!(user["span"]["name"], "suppressed");
    assert_eq!(user["span"]["marker"], "user-marker");
    assert!(
        user["spans"]
            .as_array()
            .unwrap()
            .iter()
            .any(|span| span["name"] == "suppressed" && span["marker"] == "user-marker")
    );

    let logs = messages(&data);
    assert!(logs.contains(&"with internal suppressed parent"));
    assert!(logs.contains(&"inside user suppressed span"));
}
