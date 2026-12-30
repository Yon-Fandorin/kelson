//! Tests how language tags and POSIX locales select a supported language.

use kelson_i18n::Languages;

// Returns what `find` chooses for `tag` among `supported`.
#[expect(clippy::unwrap_used, reason = "a helper that only the tests call")]
fn found(supported: &[&str], tag: &str) -> Option<String> {
    let languages = Languages::new(supported).unwrap();

    languages.find(tag).map(|language| language.to_string())
}

#[test]
fn find_reads_one_tag_or_posix_locale() {
    let supported = ["en", "ko", "fr-CA"];
    for (tag, expected) in [
        ("ko", Some("ko")),
        ("ko_KR.UTF-8", Some("ko")),
        ("ko_KR@dict", Some("ko")),
        ("KO-kr", Some("ko")),
        (" ko ", Some("ko")),
        ("fr", Some("fr-CA")),
        ("fr-BE", Some("fr-CA")),
        ("", None),
        ("ja", None),
        ("ko-!", None),
        ("ko-KR-1!!!", None),
        ("ko, en", None),
        ("ko;q=1", None),
        ("*", None),
        ("C", None),
        ("POSIX", None),
    ] {
        assert_eq!(found(&supported, tag).as_deref(), expected, "{tag:?}");
    }
}

#[test]
fn find_leaves_out_extensions() {
    let supported = ["en", "ko-KR"];
    for (tag, expected) in [
        ("ko-KR-u-ca-gregory", Some("ko-KR")),
        ("ko_KR_U_CA_gregory", Some("ko-KR")),
        ("ko-t-ja-u-nu-latn", Some("ko-KR")),
        ("ko-KR-x-a", Some("ko-KR")),
        ("ko-x-u-u", Some("ko-KR")),
        ("en-US-u-ca-gregory", Some("en")),
        // These extensions are not well formed.
        ("ko-u", None),
        ("ko-u-a-foo", None),
        ("ko-x", None),
        ("ko-u-ca-gregorian", None),
        ("ko-x-gregorian", None),
        ("ko-u-ca-U-nu", None),
        ("ko-u-ca-", None),
        ("ko-u-c!", None),
        ("ko-!-ca", None),
        ("x-ko", None),
    ] {
        assert_eq!(found(&supported, tag).as_deref(), expected, "{tag:?}");
    }
}

#[test]
fn a_locale_modifier_can_name_the_script() {
    for (supported, locale, expected) in [
        (
            &["en", "sr-Cyrl", "sr-Latn"][..],
            "sr_RS.UTF-8@latin",
            Some("sr-Latn"),
        ),
        (
            &["en", "uz-Latn", "uz-Cyrl"][..],
            "uz_UZ@cyrillic",
            Some("uz-Cyrl"),
        ),
        (
            &["en", "ks-Arab", "ks-Deva"][..],
            "ks_IN@devanagari",
            Some("ks-Deva"),
        ),
        // The other script is not a fallback.
        (&["en", "sr-Cyrl"][..], "sr_RS@latin", None),
        // A script written in the tag wins, and other modifiers name no script.
        (
            &["en", "sr-Latn", "sr-Cyrl"][..],
            "sr-Cyrl@latin",
            Some("sr-Cyrl"),
        ),
        (&["en", "de-DE"][..], "de_DE@euro", Some("de-DE")),
    ] {
        assert_eq!(
            found(supported, locale).as_deref(),
            expected,
            "{supported:?} {locale}"
        );
    }
}

#[test]
fn the_requested_language_comes_before_parents_and_other_regions() {
    for (supported, tag, expected) in [
        // The tag itself comes first, then the most specific language within it.
        (&["en", "de-DE", "de"][..], "de", "de"),
        (&["en", "en-GB", "en-US"][..], "en", "en"),
        (&["ja", "en-GB", "en-US"][..], "en", "en-GB"),
        (
            &["en", "ca-ES", "ca-ES-valencia"][..],
            "ca",
            "ca-ES-valencia",
        ),
        (&["en", "ca", "ca-valencia"][..], "ca", "ca"),
        (
            &["en", "ca", "ca-ES-valencia"][..],
            "ca-ES",
            "ca-ES-valencia",
        ),
        // A language with another variant is not within the request.
        (&["en", "de-1996", "de"][..], "de-1901", "de"),
        // The most specific parent comes next, even with a sibling listed first.
        (&["en", "de-CH", "de", "de-DE"][..], "de-DE-1901", "de-DE"),
        (&["en", "pt-BR", "pt"][..], "pt-PT", "pt"),
        (&["en", "sl", "sl-rozaj"][..], "sl-rozaj-biske", "sl-rozaj"),
    ] {
        assert_eq!(
            found(supported, tag).as_deref(),
            Some(expected),
            "{supported:?} {tag}"
        );
    }
}

#[test]
fn another_region_of_the_language_follows_the_listed_order() {
    for (supported, tag, expected) in [
        (&["en", "pt-BR", "pt-PT"][..], "pt-AO", Some("pt-BR")),
        (&["en", "pt-PT", "pt-BR"][..], "pt-AO", Some("pt-PT")),
        // A language whose region does not contradict the request comes first.
        (
            &["en", "de-CH", "de-1996"][..],
            "de-AT-1901",
            Some("de-1996"),
        ),
        // Another script is another written language.
        (
            &["en", "sr-Cyrl-RS", "sr-Latn-ME"][..],
            "sr-Latn-RS",
            Some("sr-Latn-ME"),
        ),
        (&["en", "sr-Cyrl"][..], "sr-Latn", None),
        // `und` names no language, so no other region stands in for it.
        (&["en", "und-GB"][..], "und-US", None),
        (&["en", "und-GB"][..], "und", Some("und-GB")),
    ] {
        assert_eq!(
            found(supported, tag).as_deref(),
            expected,
            "{supported:?} {tag}"
        );
    }
}

#[test]
fn chinese_regions_imply_a_writing_system() {
    let by_script = ["en", "zh-Hans", "zh-Hant"];
    let by_region = ["en", "zh-CN", "zh-TW"];
    for (supported, tag, expected) in [
        (&by_script[..], "zh-TW", Some("zh-Hant")),
        (&by_script[..], "zh-HK", Some("zh-Hant")),
        (&by_script[..], "zh-MO", Some("zh-Hant")),
        (&by_script[..], "zh-CN", Some("zh-Hans")),
        // The listed order must not decide between the writing systems.
        (&["en", "zh-Hant", "zh-Hans"][..], "zh-CN", Some("zh-Hans")),
        (&["en", "zh-Hant", "zh-Hans"][..], "zh-SG", Some("zh-Hans")),
        (&by_region[..], "zh-HK", Some("zh-TW")),
        (&by_region[..], "zh-Hant", Some("zh-TW")),
        (&by_region[..], "zh-Hans", Some("zh-CN")),
        (&["en", "zh-TW", "zh-CN"][..], "zh-SG", Some("zh-CN")),
        // A script parent comes before a parent without a script.
        (&["en", "zh", "zh-Hant"][..], "zh-TW", Some("zh-Hant")),
        (&["en", "zh", "zh-Hant"][..], "zh-CN", Some("zh")),
        (
            &["en", "zh", "zh-TW", "zh-Hant"][..],
            "zh-Hant-TW",
            Some("zh-Hant"),
        ),
        (
            &["en", "zh", "zh-TW", "zh-Hant"][..],
            "zh-TW",
            Some("zh-TW"),
        ),
        // The other writing system is not a fallback.
        (&["en", "zh-Hans"][..], "zh-TW", None),
        (&["en", "zh-CN"][..], "zh-Hant", None),
        // A bare `zh` names neither.
        (&["en", "zh-Hant"][..], "zh", Some("zh-Hant")),
        (&["en", "zh-TW"][..], "zh", Some("zh-TW")),
    ] {
        assert_eq!(
            found(supported, tag).as_deref(),
            expected,
            "{supported:?} {tag}"
        );
    }
}

#[test]
fn for_tag_and_for_tags_fall_back_to_the_default() {
    let languages = Languages::new(["en", "ko", "ja"]).unwrap();
    assert_eq!(languages.for_tag("ko-KR").as_str(), "ko");
    for unusable in ["", "fr", "ko-!"] {
        assert_eq!(languages.for_tag(unusable).as_str(), "en", "{unusable:?}");
    }

    // The first tag that the application supports wins.
    assert_eq!(languages.for_tags(["fr", "ja", "ko"]).as_str(), "ja");
    assert_eq!(
        languages.for_tags(vec![String::from("ko_KR")]).as_str(),
        "ko"
    );
    assert_eq!(languages.for_tags(["fr", "de"]).as_str(), "en");
    assert_eq!(languages.for_tags([""; 0]).as_str(), "en");
}

#[test]
fn a_language_in_the_requested_script_comes_before_one_that_names_none() {
    for (supported, tag, expected) in [
        (["en", "zh", "zh-TW"], "zh-HK", "zh-TW"),
        (["en", "zh", "zh-TW"], "zh-Hant", "zh-TW"),
        (["en", "zh", "zh-TW"], "zh-CN", "zh"),
        (["en", "zh", "zh-TW"], "zh", "zh"),
        (["en", "zh", "zh-HK"], "zh-Hant", "zh-HK"),
        (["en", "sr", "sr-Latn-ME"], "sr-Latn-RS", "sr-Latn-ME"),
    ] {
        let found = Languages::new(supported).unwrap().find(tag);

        assert_eq!(found.unwrap().as_str(), expected, "{supported:?} {tag}");
    }
}
