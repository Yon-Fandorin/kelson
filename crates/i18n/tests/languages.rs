//! Tests how `Languages` builds and validates a list of supported languages.

use std::{
    collections::HashSet,
    panic::{RefUnwindSafe, UnwindSafe},
    ptr,
};

use kelson_i18n::{__private::stand_ins, Language, Languages};

#[test]
fn the_first_language_is_the_default_and_the_order_stays() {
    let languages = Languages::new(["ko", "en", "ja"]).unwrap();
    assert_eq!(languages.default_language().as_str(), "ko");

    let listed = languages
        .iter()
        .map(|language| language.as_str())
        .collect::<Vec<_>>();
    assert_eq!(listed, ["ko", "en", "ja"]);
}

// A language also knows the default of its list, which does not tell two languages apart.
#[test]
fn a_language_is_its_tag_whatever_list_it_is_from() {
    let korean = |default: &str| {
        let languages = Languages::new([default, "ko"]).unwrap();

        languages.for_tag("ko")
    };

    assert_eq!(korean("en"), korean("ja"));
    assert_eq!(HashSet::from([korean("en"), korean("ja")]).len(), 1);
}

#[test]
fn stand_ins_end_in_the_default_of_the_list_and_are_kept() {
    let english_first = Languages::new(["en-US", "ko-KR"]).unwrap();
    let after_english = english_first.for_tag("ko");
    let after_japanese = Languages::new(["ja", "ko-KR"]).unwrap().for_tag("ko");
    let names = |language| {
        stand_ins(language)
            .iter()
            .copied()
            .map(Language::as_str)
            .collect::<Vec<_>>()
    };

    assert_eq!(names(after_english), ["ko-KR", "ko", "en-US", "en"]);
    assert_eq!(names(after_japanese), ["ko-KR", "ko", "ja"]);
    assert!(ptr::eq(stand_ins(after_english), stand_ins(after_english)));
    // The default itself is listed once, not again as the default.
    let english = english_first.default_language();
    assert_eq!(names(english), ["en-US", "en"]);
}

// Closures, spawned tasks and code that catches panics take them as they are.
#[test]
fn a_language_and_a_list_are_small_copies() {
    fn assert_copied<T: Copy + Send + Sync + Unpin + UnwindSafe + RefUnwindSafe + 'static>() {}

    assert_copied::<Language>();
    assert_copied::<Languages>();
    // They have the size of a reference and of a slice.
    assert_eq!(size_of::<Language>(), size_of::<usize>());
    assert_eq!(size_of::<Languages>(), 2 * size_of::<usize>());

    // The tag outlives the list value that it was taken from.
    let korean: &'static str = Languages::new(["ko"]).unwrap().default_language().as_str();
    assert_eq!(korean, "ko");
}

#[test]
fn tags_are_respelled_in_their_usual_form() {
    let tags = [
        "EN",
        "pt_br",
        "ZH-hant-tw",
        "ES-419",
        "de-FONIPA-1901",
        "UND-us",
    ];
    let languages = Languages::new(tags).unwrap();

    let listed = languages
        .iter()
        .map(|language| language.to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        listed,
        [
            "en",
            "pt-BR",
            "zh-Hant-TW",
            "es-419",
            "de-1901-fonipa",
            "und-US"
        ]
    );
}

#[test]
fn unusable_lists_are_refused() {
    let malformed = [
        "",
        "e",
        "12",
        "engl",
        "abcdefghi",
        "bad tag",
        "*",
        "ko.UTF-8",
        "ko@dict",
        "ko-",
        "ko-KR-1!!!",
        "ko-!",
        "ko-KR-abcd",
        "de-DE-1996-1996",
        "en-u-ca-buddhist",
        "ko-KR-Kore",
    ];
    for tag in malformed {
        let error = Languages::new(["en", tag]).unwrap_err();
        assert_eq!(error.to_string(), format!("`{tag}` is not a language tag"));
    }

    for (tags, problem) in [
        (&[][..], "no language is listed"),
        (&["en", "ko", "EN"][..], "`en` is listed twice"),
        (&["ko-KR", "ko_kr"][..], "`ko-KR` is listed twice"),
    ] {
        let error = Languages::new(tags).unwrap_err();
        assert_eq!(error.to_string(), problem, "{tags:?}");
    }
}
