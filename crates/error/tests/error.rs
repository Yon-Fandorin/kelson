//! The common error type: conversion, context, and records.

use std::{error::Error as StdError, fmt, io};

use kelson_error::{Context, Error, ErrorRecord, Kind, Retry, Violation, Violations, builtin};

#[test]
fn context_preserves_the_original_io_error() {
    let result: io::Result<()> = Err(io::Error::other("disk full"));
    let error = result.context("loading config").unwrap_err();
    assert_eq!(error.kind(), Kind::Internal);
    assert_eq!(error.code(), builtin::INTERNAL);
    assert!(error.is::<io::Error>());
    assert_eq!(error.to_record().causes, ["disk full"]);
    assert_eq!(error.contexts(), ["loading config"]);
    assert_eq!(format!("{error:#}"), "loading config: disk full");

    let boxed = error.into_boxed_dyn_error();
    assert_eq!(boxed.to_string(), "loading config");
    assert_eq!(
        boxed.source().map(ToString::to_string).as_deref(),
        Some("disk full")
    );
}

#[test]
fn context_preserves_errors_converted_from_violations() {
    let mut violations = Violations::new();
    violations.push(Violation::new("/id", "order.invalid_id"));
    let result: Result<(), Violations> = Err(violations.clone());
    let error = result.with_context(|| "checking order").unwrap_err();

    assert_eq!(error.contexts(), ["checking order"]);
    assert_eq!(error.code(), builtin::VALIDATION_FAILED);
    assert_eq!(error.violations(), Some(&violations));
}

#[test]
fn public_text_replaces_default_messages_but_not_diagnostics() {
    for error in [
        Error::msg("lookup"),
        None::<()>.context("lookup").unwrap_err(),
        None::<()>.with_context(|| "lookup").unwrap_err(),
    ] {
        assert_eq!(error.kind(), Kind::Internal);
        let error = error
            .with_public_message("first")
            .with_public_message("last");
        assert_eq!(error.to_string(), "lookup");
        assert_eq!(format!("{error:#}"), "lookup");
        assert_eq!(error.to_record().causes, ["lookup"]);
        assert!(!error.is_public());
    }

    let error = Error::from_kind(Kind::NotFound)
        .with_public_message("first")
        .with_public_message("last");
    assert_eq!(error.to_string(), "last");
    assert_eq!(error.public_message(), Some("last"));
}

#[test]
fn handler_retry_follows_the_kind_unless_set() {
    let retryable = [
        Kind::Aborted,
        Kind::ResourceExhausted,
        Kind::Internal,
        Kind::Unavailable,
        Kind::DeadlineExceeded,
    ];
    for kind in Kind::ALL.iter().copied() {
        let expected = if retryable.contains(&kind) {
            Retry::Backoff
        } else {
            Retry::Never
        };

        assert_eq!(Error::from_kind(kind).handler_retry(), expected, "{kind}");
    }

    let internal = Error::from_kind(Kind::Internal);
    assert_eq!(
        internal.with_handler_retry(Retry::Never).handler_retry(),
        Retry::Never
    );

    let invalid = Error::from_kind(Kind::InvalidArgument);
    assert_eq!(
        invalid.with_handler_retry(Retry::Backoff).handler_retry(),
        Retry::Backoff
    );
}

#[test]
fn boxing_without_context_returns_the_original_error() {
    let boxed = Error::from(io::Error::other("disk full")).into_boxed_dyn_error();
    assert_eq!(boxed.to_string(), "disk full");
    assert!(boxed.is::<io::Error>());
}

#[test]
fn each_view_lists_nested_context_in_its_order() {
    let error = Error::msg("disk full")
        .context("writing")
        .context("saving order");
    assert_eq!(error.to_string(), "saving order");
    assert_eq!(format!("{error:#}"), "saving order: writing: disk full");
    assert_eq!(error.contexts(), ["writing", "saving order"]);
    assert_eq!(error.to_record().contexts, ["saving order", "writing"]);
}

#[test]
fn a_record_keeps_the_public_view() {
    let record = Error::new(Kind::NotFound, "order.missing")
        .with_status(410)
        .with_public_message("order gone")
        .to_record();
    assert_eq!(record.code, "order.missing");
    assert_eq!(record.kind, Kind::NotFound);
    assert_eq!(record.status, 410);
    assert_eq!(record.public_message.as_deref(), Some("order gone"));
}

#[test]
fn journal_records_accept_new_kinds_without_losing_the_original_details() {
    let json = r#"{"code":"order.missing","kind":"not_found","status":410,
        "public_message":"order gone","contexts":["loading"],"causes":[],"args":{"id":7}}"#;
    let mut record: ErrorRecord = serde_json::from_str(json).unwrap();
    assert_eq!(record.kind, Kind::NotFound);

    let newer = json.replace("not_found", "new_kind");
    record.kind = Kind::Internal;
    assert_eq!(serde_json::from_str::<ErrorRecord>(&newer).unwrap(), record);
}

#[test]
fn context_closures_run_only_on_failure() {
    let result: io::Result<u32> = Ok(1);
    let value = result.with_context(|| -> &str { panic!("the result is Ok") });
    assert_eq!(value.unwrap(), 1);

    let value = Some(2).with_context(|| -> &str { panic!("the option is Some") });
    assert_eq!(value.unwrap(), 2);
}

#[test]
fn cyclic_sources_terminate_in_logs_and_records() {
    #[derive(Debug)]
    struct Loop(u8);

    impl fmt::Display for Loop {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "cause {}", self.0)
        }
    }

    impl StdError for Loop {
        fn source(&self) -> Option<&(dyn StdError + 'static)> {
            static FIRST: Loop = Loop(1);
            static SECOND: Loop = Loop(2);

            Some(match self.0 {
                0 => self,
                1 => &SECOND,
                _ => &FIRST,
            })
        }
    }

    for error in [Error::from(Loop(0)), Error::from(Loop(3))] {
        // The same type can have distinct vtables across compilation units.
        let count = error.source_chain().take(4).count();
        assert!(count < 4);
        let record = error.to_record();
        assert_eq!(record.causes.len(), count);
        assert_eq!(format!("{error:#}"), record.causes.join(": "));
        assert!(format!("{error:?}").contains("cause"));
    }

    // One `source` method returns both links of this cycle, so each appears once.
    assert_eq!(
        Error::from(Loop(3)).to_record().causes,
        ["cause 3", "cause 1", "cause 2"]
    );
}

#[test]
fn a_source_can_share_its_wrappers_address() {
    #[derive(Debug)]
    #[repr(transparent)]
    struct Wrapper(io::Error);

    impl fmt::Display for Wrapper {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("wrapper")
        }
    }

    impl StdError for Wrapper {
        fn source(&self) -> Option<&(dyn StdError + 'static)> {
            Some(&self.0)
        }
    }

    let error = Error::from(Wrapper(io::Error::other("inner")));
    assert_eq!(error.to_record().causes, ["wrapper", "inner"]);
}
