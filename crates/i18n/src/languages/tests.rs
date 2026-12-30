//! Covers what stays in memory of the lists, which the public API does not show.

use std::ptr;

use super::Languages;

// Returns the list of `tags`.
fn list(tags: &[&str]) -> Languages {
    Languages::new(tags).unwrap()
}

#[test]
fn an_equal_list_is_the_one_built_before() {
    let first = list(&["en", "pt-BR"]);
    assert!(ptr::eq(first.0, list(&["EN", "pt_br"]).0));

    // Other tags, another order and another length each make another list.
    for tags in [
        &["en", "pt-PT"][..],
        &["pt-BR", "en"],
        &["en"],
        &["en", "pt-BR", "ko"],
    ] {
        let other = list(tags);
        assert!(!ptr::eq(first.0, other.0), "{tags:?}");
        assert_ne!(first, other, "{tags:?}");
    }
}
