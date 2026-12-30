//! What each form of `assert_catalog!` asks of the translations that `texts!` reads, and what it
//! finds wrong with them.

#![cfg(all(feature = "testkit", feature = "derive"))]
#![allow(
    unnameable_test_items,
    reason = "each test calls the function that a form generates in it, not the harness"
)]

use kelson_error::{CodeInfo, Error, Kind};

mod text {
    // The `/` at the end does not show in the path of a failure.
    kelson_i18n::texts!("tests/catalog_locales/", ["en", "ko"], partial = ["ja"]);
}

#[expect(dead_code, reason = "only the check reads it")]
mod wrong {
    kelson_i18n::texts!("tests/catalog_wrong", ["en"]);
}

#[expect(dead_code, reason = "only the codes are checked")]
#[derive(Debug, Error)]
enum ShopError {
    #[error(FailedPrecondition, "sold out")]
    SoldOut,
    // Korean does not translate it.
    #[error(FailedPrecondition, "closed")]
    Closed,
}

// A code that is made at run time, which Korean does not translate either.
const RANGE: CodeInfo = CodeInfo::new("shop.range", Kind::InvalidArgument, "out of range");

// Returns what a failing test shows when Korean lacks `keys`, on a line of its own.
fn shown(keys: &str) -> String {
    format!(
        "\ntests/catalog_locales/ko/errors.ftl: `ko` has no translation of {keys}; add \
         `<key> = ..` there for each, or list `ko` in `partial`"
    )
}

#[test]
fn the_forms_without_complete_let_translations_be_missing() {
    {
        kelson_error::assert_catalog!(text::all());
        kelson_catalog().unwrap();
    }

    {
        kelson_error::assert_catalog!(text::all(), [RANGE]);
        kelson_catalog().unwrap();
    }
}

#[test]
fn the_complete_forms_fail_for_a_missing_translation_of_a_complete_language() {
    // Neither the English default nor the partial `ja` needs a message.
    {
        kelson_error::assert_catalog!(text::all(), complete);
        assert_eq!(
            format!("{:?}", kelson_catalog().unwrap_err()),
            shown("`shop-closed`")
        );
    }

    {
        kelson_error::assert_catalog!(text::all(), [RANGE], complete,);
        assert_eq!(
            format!("{:?}", kelson_catalog().unwrap_err()),
            shown("`shop-closed`, `shop-range`")
        );
    }
}

#[test]
fn a_mistake_is_named_with_the_file_and_line_of_its_message() {
    kelson_error::assert_catalog!(wrong::all());
    let shown = format!("{:?}", kelson_catalog().unwrap_err());

    assert_eq!(
        shown.lines().skip(1).collect::<Vec<_>>(),
        [
            "tests/catalog_wrong/en/app.ftl:1: `shop-closed` translates an error, which a text \
             does not; move it to `errors.ftl`",
            "tests/catalog_wrong/en/errors.ftl:2: `shop-sold_out.help` uses `$count`, which is \
             not a public argument of the error",
            "tests/catalog_wrong/en/errors.ftl:3: `shop-stale` is not the key of a public code, \
             so it is never shown; correct it, or list a code that is made at run time in \
             `assert_catalog!`",
        ]
    );
}
