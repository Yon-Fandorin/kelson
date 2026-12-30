//! Checks the spelling of valid tags and the rejection of malformed tags.

use super::usual_spelling;

#[test]
fn a_usual_spelling_is_one_the_crate_reads() {
    assert_eq!(usual_spelling("EN").as_deref(), Some("en"));
    assert_eq!(usual_spelling("zh_HANT_tw").as_deref(), Some("zh-Hant-TW"));
    assert_eq!(usual_spelling("es-419").as_deref(), Some("es-419"));
    assert_eq!(
        usual_spelling("sl-rozaj-1994").as_deref(),
        Some("sl-1994-rozaj")
    );
    for tag in [
        "",
        "e",
        "en-",
        "abcd",
        "en-US-x-a",
        "en-abc",
        "en-valencia-valencia",
    ] {
        assert_eq!(usual_spelling(tag), None, "{tag}");
    }
}
