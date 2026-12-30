//! The language chosen for an `Accept-Language` value.

use kelson_i18n::Languages;

// Checks each header of `cases` against the language it chooses among `supported`.
#[expect(clippy::unwrap_used, reason = "a helper that only the tests call")]
fn assert_chosen(supported: &[&str], cases: &[(&str, &str)]) {
    let languages = Languages::new(supported).unwrap();
    for (header, expected) in cases {
        assert_eq!(
            languages.for_header(header).as_str(),
            *expected,
            "{supported:?} {header:?}"
        );
    }
}

#[cfg(feature = "axum")]
#[test]
fn readable_header_lines_form_one_list_in_request_order() {
    use kelson_i18n::axum::http::{HeaderMap, HeaderValue, header::ACCEPT_LANGUAGE};

    let languages = Languages::new(["en", "ko", "ja"]).unwrap();
    let mut headers = HeaderMap::new();
    assert_eq!(languages.for_headers(&headers).as_str(), "en");

    headers.append(ACCEPT_LANGUAGE, HeaderValue::from_static("en;q=0.1"));
    headers.append(
        ACCEPT_LANGUAGE,
        HeaderValue::from_bytes(b"\xff, en").unwrap(),
    );
    headers.append(ACCEPT_LANGUAGE, HeaderValue::from_static("ko-KR"));
    headers.append(ACCEPT_LANGUAGE, HeaderValue::from_static("ja"));
    assert_eq!(languages.for_headers(&headers).as_str(), "ko");
}

#[test]
fn weights_order_the_request_and_ties_keep_it() {
    assert_chosen(
        &["en", "ko", "fr-CA"],
        &[
            ("ko", "ko"),
            ("KO-kr", "ko"),
            ("fr", "fr-CA"),
            ("fr, en;q=0.8, fr-CA;q=0.1", "en"),
            ("de-DE, ko;q=0.8, en;q=0.2", "ko"),
            ("en;q=0.1, ko;q=0.9", "ko"),
            ("en; q=0.1, ko; Q=0.9", "ko"),
            ("ko;q=0.5, en;q=0.5", "ko"),
            ("en;q=0.5, ko;q=0.5", "en"),
            ("ko-KR, en;q=0.8, *;q=0.1", "ko"),
            ("ko;q=0, en", "en"),
            ("*;q=1, en;q=0, fr;q=0", "ko"),
            // Of a range written twice, the higher weight counts.
            ("ko;q=0, ko", "ko"),
            ("ko;q=0.2, en;q=0.5, ko;q=0.8", "ko"),
            // Extensions do not change the language that a range asks for.
            ("ko-KR-u-ca-gregory, en;q=0.5", "ko"),
        ],
    );
}

#[test]
fn unusable_ranges_are_skipped() {
    assert_chosen(
        &["en", "ko", "ja"],
        &[
            ("", "en"),
            (" , ;", "en"),
            ("fr", "en"),
            ("ja;q=invalid, ko", "ko"),
            ("ja;q=1.5, ko;q=0.1", "ko"),
            ("ja;q=-0.1, ko;q=0.1", "ko"),
            ("ja;q=NaN, ko;q=0.1", "ko"),
            ("ja;level=1, ko;q=0.1", "ko"),
            ("ja;q=1;q=1, ko;q=0.1", "ko"),
            ("ja_JP.UTF-8, ko;q=0.1", "ko"),
            ("ja-!, ko;q=0.1", "ko"),
            ("ja-u, ko;q=0.1", "ko"),
        ],
    );
}

#[test]
fn wildcard_takes_the_first_listed_language_that_is_left() {
    assert_chosen(
        &["en", "de", "ko"],
        &[
            ("*", "en"),
            ("ja, *;q=0.5", "en"),
            ("*, en;q=0", "de"),
            ("*, en;q=0.1", "de"),
            ("de, *;q=0.5", "de"),
            ("ko;q=0.9, *;q=0.5", "ko"),
        ],
    );
    assert_chosen(&["en-US", "ko"], &[("*, en;q=0", "ko")]);
    // The script that a region implies makes a parent here too.
    assert_chosen(&["en", "zh-Hant"], &[("zh-TW, *;q=0.5", "zh-Hant")]);
}

#[test]
fn direct_ranges_take_priority_over_wildcard_candidates() {
    assert_chosen(
        &[
            "en",
            "und-US",
            "fr-CA-fonipa",
            "fr-FR",
            "ko",
            "ko-KR-fonipa",
        ],
        &[
            ("fr-CA", "fr-CA-fonipa"),
            ("fr-CA, en;q=0.8, *;q=0.1", "fr-CA-fonipa"),
            ("ko-KR, en;q=0.8, *;q=0.1", "ko-KR-fonipa"),
            ("und, *;q=0", "und-US"),
            ("fr-BE, en;q=0.8, *;q=0.1", "en"),
        ],
    );
    // A language left to the wildcard still serves as a parent.
    assert_chosen(&["en", "ko"], &[("ko-KR, en;q=0.8, *;q=0.1", "ko")]);
}

#[test]
fn parents_siblings_and_variants_serve_a_range() {
    assert_chosen(
        &["en", "ko", "ko-KR", "zh", "zh-TW", "zh-Hant"],
        &[
            ("zh-Hant-TW", "zh-Hant"),
            ("zh-Hant-TW, en;q=0.5", "zh-Hant"),
            ("ko-KR, ko;q=0, en;q=0.5", "ko-KR"),
        ],
    );
    assert_chosen(&["en", "pt-BR"], &[("pt-PT, en;q=0.9", "pt-BR")]);
    assert_chosen(
        &["en", "zh-Hans", "zh-Hant"],
        &[("zh-TW, zh-CN;q=0.5", "zh-Hant")],
    );
    // A different script in the same region does not rule out a parent.
    assert_chosen(
        &["en", "zh-Hans-TW", "zh-Hant"],
        &[
            ("zh-TW, en;q=0.5", "zh-Hant"),
            ("zh-TW, en;q=0.5, *;q=0.1", "zh-Hant"),
        ],
    );
    assert_chosen(
        &["en", "de-1901-fonipa", "ko"],
        &[("de-1901, *;q=0", "de-1901-fonipa")],
    );
}

#[test]
fn a_borrowed_language_gives_way_to_a_closer_parent() {
    assert_chosen(
        &["en", "zh", "zh-Hant"],
        &[
            ("zh-TW,zh-Hant;q=0.9,en;q=0.8", "zh-Hant"),
            ("zh-TW,en;q=0.9,zh-Hant;q=0.8", "zh-Hant"),
            ("zh-TW,en;q=0.9,zh-Hant;q=0.8,*;q=0.1", "zh-Hant"),
            ("zh-TW,zh-Hant;q=0", "zh"),
        ],
    );
    assert_chosen(
        &["en", "zh-HK", "zh-Hant"],
        &[("zh-TW,en;q=0.9,zh-Hant;q=0.8", "zh-Hant")],
    );
    // Another region that a lower range covers is not a parent.
    assert_chosen(
        &["en", "zh-HK", "zh-Hant-MO"],
        &[("zh-TW,zh-Hant;q=0.9", "zh-HK")],
    );
    assert_chosen(
        &["en", "sr", "sr-Latn"],
        &[("sr-Latn-RS,sr-Latn;q=0.9", "sr-Latn")],
    );
    assert_chosen(
        &["en", "de", "de-1901"],
        &[("de-1901-fonipa,de-1901;q=0.9", "de-1901")],
    );
    // Of equally close parents, the one that the header prefers comes first.
    assert_chosen(
        &["en", "de", "de-DE", "de-1901"],
        &[
            ("de-DE-1901,de-1901;q=0.8,de-DE;q=0.7", "de-1901"),
            ("de-DE-1901,de-1901;q=0.7,de-DE;q=0.8", "de-DE"),
        ],
    );
}

#[test]
fn a_lower_range_keeps_its_weight_when_there_is_nothing_to_borrow() {
    assert_chosen(
        &["en", "zh-Hans", "zh-Hant"],
        &[("zh-TW,en;q=0.9,zh-Hant;q=0.8", "en")],
    );
    assert_chosen(
        &["en", "zh-HK", "zh-Hant"],
        &[("zh-TW,en;q=0.9,zh-Hant;q=0.8,*;q=0.1", "en")],
    );
}

#[test]
fn a_range_without_a_script_keeps_the_script_of_a_higher_one() {
    // A browser lists a regional tag and then its language.
    assert_chosen(
        &["en", "zh-Hans", "zh-Hant"],
        &[
            ("zh-TW,zh;q=0.9,en-US;q=0.8,en;q=0.7", "zh-Hant"),
            ("zh-HK,zh;q=0.9,en;q=0.8", "zh-Hant"),
            // The weight decides which range is higher, not its place in the header.
            ("zh;q=0.9,zh-TW", "zh-Hant"),
            ("zh,zh-TW;q=0.9", "zh-Hans"),
            // A language that a more specific range covers keeps the weight of that range.
            ("zh-TW,zh;q=0.9,zh-Hant;q=0.5", "zh-Hans"),
            // Of two higher scripts, the one of the highest range counts.
            ("zh-TW,zh-CN;q=0.9,zh;q=0.8", "zh-Hant"),
        ],
    );
    assert_chosen(
        &["en", "zh-Hant", "zh-Hans"],
        &[("zh-CN,zh;q=0.9,en;q=0.8", "zh-Hans")],
    );
    assert_chosen(
        &["en", "zh-CN", "zh-TW"],
        &[("zh-HK,zh;q=0.9,en;q=0.8", "zh-TW")],
    );
    assert_chosen(
        &["en", "zh", "zh-Hant"],
        &[("zh-TW,zh;q=0.9,en;q=0.8", "zh-Hant")],
    );
    assert_chosen(
        &["en", "sr-Cyrl", "sr-Latn"],
        &[("sr-Latn-RS,sr;q=0.9,en;q=0.8", "sr-Latn")],
    );
    // A plain `zh` may be in either script, so a region that implies the same one comes first.
    assert_chosen(
        &["en", "zh", "zh-TW"],
        &[
            ("zh-HK,zh;q=0.9,en;q=0.8", "zh-TW"),
            ("zh-Hant-HK,zh-Hant;q=0.9,en;q=0.8", "zh-TW"),
            ("zh-MO,en;q=0.8", "zh-TW"),
            ("zh-CN,zh;q=0.9,en;q=0.8", "zh"),
            ("zh,en;q=0.8", "zh"),
        ],
    );
    // The user also asked for the language, so the other script serves when it is the only one.
    assert_chosen(
        &["en", "zh-Hans"],
        &[("zh-TW,zh;q=0.9,en;q=0.8", "zh-Hans")],
    );
    // Only the same language passes its script on, and a range keeps a script of its own.
    assert_chosen(
        &["en", "zh-Hans", "zh-Latn"],
        &[("sr-Latn, zh;q=0.9", "zh-Hans")],
    );
    assert_chosen(
        &["en", "zh-Hant-CN", "zh-Hans-CN"],
        &[("zh-TW, zh-CN;q=0.9", "zh-Hans-CN")],
    );
    // A region that implies no script passes nothing on.
    assert_chosen(&["fr", "en-US", "en"], &[("en-GB,en;q=0.9", "en")]);
}

#[test]
fn a_refused_script_also_refuses_the_regions_that_imply_it() {
    // The default is `zh-TW` here, so only a refusal moves the choice away from it.
    assert_chosen(
        &["zh-TW", "en"],
        &[("zh-Hant;q=0", "en"), ("zh-Hant-TW;q=0", "en")],
    );
    assert_chosen(&["en", "zh-TW", "zh-CN"], &[("zh, zh-Hant;q=0", "zh-CN")]);
    // A region that the header asks for is not refused along with its script.
    assert_chosen(
        &["en", "zh-TW"],
        &[
            ("zh-TW;q=0.5, zh-Hant;q=0", "zh-TW"),
            ("zh-Hant-TW, zh-Hant;q=0", "zh-TW"),
        ],
    );
    assert_chosen(
        &["en", "zh-HK"],
        &[("zh-HK;q=0.1, zh-Hant-HK;q=0", "zh-HK")],
    );
    // Only a refusal reaches the regions this way.
    assert_chosen(
        &["en", "zh-TW"],
        &[
            ("zh-Hant", "zh-TW"),
            ("zh-Hant, zh-Hant;q=0", "zh-TW"),
            ("zh-hant;q=0, zh-Hant", "zh-TW"),
        ],
    );
    // The most specific range covers a tag with an explicit script.
    assert_chosen(&["en", "zh-Hant"], &[("zh;q=0, zh-Hant", "zh-Hant")]);
    assert_chosen(&["en", "zh-Hans-CN"], &[("zh-CN, zh-Hans-CN;q=0", "en")]);
}

#[test]
fn refused_languages_are_chosen_only_when_all_are_refused() {
    // Nothing requested is supported, so the first language that is not refused serves.
    assert_chosen(
        &["en", "ko"],
        &[
            ("ja, en;q=0", "ko"),
            ("en;q=0", "ko"),
            ("und;q=0", "en"),
            ("*;q=0", "en"),
            ("en;q=0, ko;q=0", "en"),
        ],
    );
    assert_chosen(
        &["en", "de-1901-fonipa", "ko"],
        &[("*;q=1, de-1901;q=0, en;q=0, ko;q=0", "en")],
    );
    assert_chosen(&["ko", "en"], &[("*;q=0", "ko"), ("ja", "ko")]);
    // Refusing a tag does not ask for another region of it.
    assert_chosen(&["en", "pt-BR"], &[("pt-PT;q=0", "en")]);
}
