//! Duplicate codes across error types fail the uniqueness check.

#![cfg(all(feature = "testkit", feature = "derive"))]

use std::{any::type_name_of_val, panic};

use kelson_error::{CodedError, Error, testkit::assert_unique_codes};

#[derive(Debug, Error)]
enum FirstError {
    #[error(NotFound, "a")]
    Shared,
}

#[derive(Debug, Error)]
#[error(prefix = "other")]
enum SecondError {
    #[error(NotFound, "b")]
    Different,
    #[error(NotFound, "c", code = "first.shared")]
    SameCode,
}

#[test]
fn reports_all_duplicates_even_when_distinct_types_share_a_name() {
    assert_eq!(FirstError::Shared.code(), SecondError::SameCode.code());
    assert_eq!(SecondError::Different.code(), "other.different");

    // Two blocks inside the same function give distinct types the same full type name.
    let first = {
        #[derive(Debug, Error)]
        enum LocalError {
            #[error(NotFound, "a")]
            Missing,
        }

        LocalError::Missing
    };

    let second = {
        #[derive(Debug, Error)]
        enum LocalError {
            #[error(NotFound, "b")]
            Missing,
        }

        LocalError::Missing
    };

    assert_eq!(type_name_of_val(&first), type_name_of_val(&second));

    let panic = panic::catch_unwind(assert_unique_codes).unwrap_err();
    let report = panic.downcast_ref::<String>().unwrap();
    assert!(
        report.contains("code `first.shared` is defined twice"),
        "{report}"
    );
    let shared = report
        .lines()
        .find(|line| line.contains("`first.shared`"))
        .unwrap();
    assert!(
        shared.contains("FirstError") && shared.contains("SecondError"),
        "{report}"
    );
    assert!(
        report.contains("code `local.missing` is defined twice"),
        "{report}"
    );
    assert!(!report.contains("other.different"), "{report}");
}
