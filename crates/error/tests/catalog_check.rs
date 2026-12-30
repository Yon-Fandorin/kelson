//! Catalog coverage and diagnostics for the sources read by `texts!`.

#![cfg(feature = "testkit")]

use kelson_error::{CodeInfo, Kind, registered_codes, testkit::check_catalog};
use kelson_i18n::__private::{ErrorSource, Source, Sources};

// What `texts!` would have read.
struct Read(&'static [Source]);

impl Sources for Read {
    fn sources(&self) -> &'static [Source] {
        self.0
    }
}

const fn source(
    tag: &'static str,
    texts: &'static [(&'static str, &'static str)],
    errors: &'static [ErrorSource],
) -> Source {
    Source {
        tag,
        partial: false,
        texts,
        errors,
        errors_file: "",
    }
}

const fn error(
    key: &'static str,
    attribute: Option<&'static str>,
    variables: &'static [&'static str],
    place: &'static str,
) -> ErrorSource {
    ErrorSource {
        key,
        attribute,
        variables,
        place,
    }
}

fn codes() -> [CodeInfo; 2] {
    [
        CodeInfo::new("cart.empty", Kind::InvalidArgument, "empty"),
        CodeInfo::new("cart.limit", Kind::InvalidArgument, "limit").with_arg_names(&["count"]),
    ]
}

// Both codes of this test, each with a message.
const BOTH: &[ErrorSource] = &[
    error("cart-empty", None, &[], "a:1"),
    error("cart-limit", None, &[], "a:2"),
];

// Returns how many codes are public: those linked into this test and the two above.
fn public_codes() -> usize {
    registered_codes()
        .iter()
        .filter(|info| info.kind != Kind::Internal)
        .count()
        + 2
}

fn check(read: &'static [Source]) -> Result<String, String> {
    check_catalog(&Read(read), &codes(), false)
}

fn check_complete(read: &'static [Source]) -> Result<String, String> {
    check_catalog(&Read(read), &codes(), true)
}

#[test]
fn reports_the_public_codes_of_each_language_with_those_of_kelson() {
    const READ: &[Source] = &[
        source(
            "en",
            &[("cart-title", "locales/en/app.ftl:1")],
            &[
                error("cart-limit", None, &["count"], "locales/en/errors.ftl:1"),
                error("cart-limit", Some("help"), &[], "locales/en/errors.ftl:2"),
                // Help alone does not translate a code.
                error("cart-empty", Some("help"), &[], "locales/en/errors.ftl:3"),
                error(
                    "kelson-kind-not_found",
                    None,
                    &[],
                    "locales/en/errors.ftl:4",
                ),
                error("kelson-status-404", None, &[], "locales/en/errors.ftl:5"),
            ],
        ),
        source("ja", &[], &[]),
    ];

    let total = public_codes();
    // Every code but the two of this test is kelson's, which has English messages.
    assert_eq!(
        check(READ).unwrap(),
        format!(
            "en: {}/{total} public codes translated\nja: 0/{total} public codes translated",
            total - 1
        )
    );
}

#[test]
fn rejects_keys_that_are_never_shown() {
    const READ: &[Source] = &[source(
        "en",
        &[],
        &[
            error("cart-stale", None, &[], "a:1"),
            error("cart-stale", Some("help"), &[], "a:2"),
            error("kelson-internal", None, &[], "a:3"),
            error("kelson-kind-stale", None, &[], "a:4"),
            error("kelson-status-600", None, &[], "a:5"),
        ],
    )];

    let problems = check(READ).unwrap_err();
    let problems: Vec<&str> = problems.lines().collect();
    assert_eq!(problems.len(), 4, "{problems:?}");
    for (problem, start) in problems.iter().zip([
        "a:1: `cart-stale` is not the key of a public code",
        "a:3: `kelson-internal` is not the key",
        "a:4: `kelson-kind-stale` is not the key",
        "a:5: `kelson-status-600` is not the key",
    ]) {
        assert!(problem.starts_with(start), "{problem}");
    }
}

#[test]
fn rejects_variables_that_are_no_public_arguments() {
    const READ: &[Source] = &[source(
        "en",
        &[],
        &[
            error("cart-empty", None, &["count"], "a:1"),
            error("cart-limit", None, &["count"], "a:2"),
            error("cart-limit", Some("help"), &["count", "cout"], "a:3"),
            error("kelson-kind-not_found", None, &["count"], "a:4"),
        ],
    )];

    assert_eq!(
        check(READ).unwrap_err().lines().collect::<Vec<_>>(),
        [
            "a:1: `cart-empty` uses `$count`, which is not a public argument of the error",
            "a:3: `cart-limit.help` uses `$cout`, which is not a public argument of the error",
            "a:4: `kelson-kind-not_found` uses `$count`, which is not a public argument of the \
             error",
        ]
    );
}

#[test]
fn rejects_the_keys_of_errors_in_other_files() {
    const READ: &[Source] = &[source(
        "en",
        &[
            ("cart-empty", "locales/en/app.ftl:1"),
            ("cart-title", "locales/en/app.ftl:2"),
            ("kelson-status-404", "locales/en/app.ftl:3"),
        ],
        &[],
    )];

    let problems = check(READ).unwrap_err();
    let problems: Vec<&str> = problems.lines().collect();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems[0].starts_with("locales/en/app.ftl:1: `cart-empty` translates an error"),
        "{problems:?}"
    );
    assert!(problems[1].contains("kelson-status-404"), "{problems:?}");
}

#[test]
fn rejects_codes_that_share_a_translation_key_or_take_a_common_one() {
    let shared = [
        CodeInfo::new("cart.empty", Kind::InvalidArgument, "first"),
        CodeInfo::new("cart.empty", Kind::InvalidArgument, "second"),
    ];
    let error = check_catalog(&Read(&[]), &shared, false).unwrap_err();
    assert!(error.contains("cart-empty"), "{error}");
    assert!(error.contains("cart.empty"), "{error}");

    let common = [CodeInfo::new(
        "kelson.status.404",
        Kind::NotFound,
        "missing",
    )];
    let error = check_catalog(&Read(&[]), &common, false).unwrap_err();
    assert!(error.contains("kelson.status.404"), "{error}");
    assert!(error.contains("kelson-status-404"), "{error}");
}

#[test]
fn a_complete_check_names_the_file_and_every_missing_key_beside_other_problems() {
    const READ: &[Source] = &[
        source("en", &[], &[]),
        Source {
            errors_file: "locales/ko/errors.ftl",
            ..source("ko", &[], &[error("cart-stale", None, &[], "a:1")])
        },
    ];

    let problems = check_complete(READ).unwrap_err();
    let problems: Vec<&str> = problems.lines().collect();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].starts_with("a:1: `cart-stale` is not the key"));
    assert_eq!(
        problems[1],
        "locales/ko/errors.ftl: `ko` has no translation of `cart-empty`, `cart-limit`; add \
         `<key> = ..` there for each, or list `ko` in `partial`"
    );
    // Without `complete`, only the key that no code has is a problem.
    assert_eq!(check(READ).unwrap_err(), problems[0]);
}

#[test]
fn a_complete_check_passes_over_partial_languages() {
    const READ: &[Source] = &[
        source("en", &[], &[]),
        Source {
            partial: true,
            ..source("ko", &[], &[])
        },
        Source {
            partial: true,
            ..source("ja", &[], &[])
        },
    ];

    check_complete(READ).unwrap();
}

#[test]
fn a_complete_check_takes_the_messages_of_an_english_default_from_the_errors() {
    const ENGLISH: &[Source] = &[source("en", &[], &[])];
    const BRITISH: &[Source] = &[source("en-GB", &[], &[])];

    check_complete(ENGLISH).unwrap();
    check_complete(BRITISH).unwrap();
}

#[test]
fn a_complete_check_requires_a_default_that_is_not_english_and_english_beside_it() {
    const READ: &[Source] = &[
        Source {
            errors_file: "locales/ko/errors.ftl",
            ..source("ko", &[], &[])
        },
        Source {
            errors_file: "locales/en/errors.ftl",
            ..source("en", &[], &[])
        },
    ];

    assert_eq!(
        check_complete(READ)
            .unwrap_err()
            .lines()
            .collect::<Vec<_>>(),
        [
            // The default cannot be partial.
            "locales/ko/errors.ftl: `ko` has no translation of `cart-empty`, `cart-limit`; add \
             `<key> = ..` there for each; Cargo notices a new file only with the `build.rs` that \
             `texts!` describes",
            "locales/en/errors.ftl: `en` has no translation of `cart-empty`, `cart-limit`; add \
             `<key> = ..` there for each, or list `en` in `partial`; Cargo notices a new file only \
             with the `build.rs` that `texts!` describes",
        ]
    );
}

#[test]
fn a_complete_check_counts_the_messages_of_kelson_in_its_languages_and_those_under_them() {
    const KOREA: &[Source] = &[source("en", &[], &[]), source("ko-KR", &[], BOTH)];
    const JAPANESE: &[Source] = &[source("en", &[], &[]), source("ja", &[], BOTH)];

    let total = public_codes();
    assert!(
        check_complete(KOREA)
            .unwrap()
            .ends_with(&format!("ko-KR: {total}/{total} public codes translated"))
    );

    // kelson has no Japanese, so the application translates the codes of kelson too.
    let problems = check_complete(JAPANESE).unwrap_err();
    assert!(problems.contains("`kelson-not_found`"), "{problems}");
    assert!(!problems.contains("cart-"), "{problems}");
}

#[test]
fn a_parent_in_the_list_does_not_stand_in_for_a_complete_language() {
    const READ: &[Source] = &[
        source("en", &[], &[]),
        source("ko", &[], BOTH),
        source("ko-KR", &[], &[]),
    ];

    let problems = check_complete(READ).unwrap_err();
    assert_eq!(problems.lines().count(), 1, "{problems}");
    assert!(
        problems.contains("`ko-KR` has no translation of `cart-empty`, `cart-limit`;"),
        "{problems}"
    );
}

#[test]
fn a_complete_check_requires_messages_of_public_codes_but_not_their_help() {
    const READ: &[Source] = &[
        source("en", &[], &[]),
        source(
            "ko",
            &[],
            &[
                error("cart-empty", None, &[], "a:1"),
                // Help alone does not translate a code.
                error("cart-limit", Some("help"), &[], "a:2"),
            ],
        ),
    ];
    let mut codes = codes().to_vec();
    codes.push(CodeInfo::new("cart.lost", Kind::Internal, "lost"));

    let problems = check_catalog(&Read(READ), &codes, true).unwrap_err();
    assert!(
        problems.contains("`ko` has no translation of `cart-limit`;"),
        "{problems}"
    );
}
