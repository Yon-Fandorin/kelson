//! The language of a request as the code that serves requests holds it.

use kelson_i18n::{
    __private::{current_language, read_language, request_language},
    Languages,
};

#[test]
fn a_request_language_changes_only_to_a_supported_one_and_remembers_what_was_read() {
    let languages = Languages::new(["en", "ko"]).unwrap();
    let requested = request_language(languages, languages.for_header("ko-KR, en;q=0.8"));
    let shared = requested.clone();
    assert_eq!(current_language(&requested).as_str(), "ko");
    assert_eq!(read_language(&requested), None);

    assert!(!shared.set("fr"));
    assert!(!shared.set("not a tag"));
    assert_eq!(requested.get().as_str(), "ko");

    assert!(shared.set("en-GB"));
    assert_eq!(current_language(&requested).as_str(), "en");
    assert_eq!(read_language(&requested).unwrap().as_str(), "ko");
    assert_eq!(requested.get().as_str(), "en");
    assert_eq!(read_language(&shared).unwrap().as_str(), "en");
}
