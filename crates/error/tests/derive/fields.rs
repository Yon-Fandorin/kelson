//! Public arguments, hidden fields and generated bindings.

use std::{backtrace::Backtrace, io};

use kelson_error::{CodedError, Error, Kind, Violation, Violations};

use super::fixtures::OrderError;

#[test]
fn derive_collects_arguments_with_a_macro_supplied_field_type() {
    macro_rules! define_error {
        ($ty:ident) => {
            #[derive(Debug, Error)]
            enum InvoiceError {
                #[error(NotFound, "invoice {id} not found")]
                Missing { id: $ty },
            }
        };
    }

    define_error!(u64);
    let error = Error::from_coded(InvoiceError::Missing { id: 42 });
    assert_eq!(error.arg_value::<u64>("id"), Some(42));
    assert_eq!(error.public_message(), Some("invoice 42 not found"));
}

#[test]
fn skipped_fields_stay_in_logs_only() {
    let error = Error::from(OrderError::BadEmail {
        email: "a@b.c".into(),
    });
    assert_eq!(error.public_message(), Some("the email is not allowed"));
    assert!(error.args().get("email").is_none());
    assert_eq!(format!("{error}"), "email a@b.c is not allowed");
}

#[test]
fn internal_errors_hide_public_details_but_keep_the_cause_chain() {
    let error = Error::from(OrderError::Storage {
        order_id: "o-3".into(),
        source: io::Error::other("disk full"),
    });

    assert_eq!(error.kind(), Kind::Internal);
    assert!(!error.is_public());
    assert!(error.args().is_empty());
    assert_eq!(error.public_message(), None);

    assert_eq!(
        format!("{error:#}"),
        "order storage failed for o-3: disk full"
    );
}

#[test]
fn an_internal_variant_hides_the_message_and_help_it_declares() {
    #[derive(Debug, Error)]
    enum LedgerError {
        #[error(Internal, "write failed", message = "try later", help = "check {path}")]
        Write { path: String },
    }

    let error = LedgerError::Write {
        path: "ledger".into(),
    };
    assert_eq!(error.public_message(), None);
    assert_eq!(error.help(), None);

    let info = &LedgerError::codes()[0];
    assert_eq!(info.public_message, None);
    assert_eq!(info.help, None);
    assert!(info.arg_names.is_empty());
}

#[test]
fn violations_survive_conversion_without_becoming_arguments() {
    #[derive(Debug, Error)]
    #[error(InvalidArgument, "invalid cart", code = "cart.invalid")]
    struct InvalidCart {
        #[error(violations)]
        issues: Violations,
    }

    let mut issues = Violations::new();
    issues.push(Violation::new("/qty", "cart.invalid_qty"));
    let error = Error::from(InvalidCart {
        issues: issues.clone(),
    });
    assert_eq!(InvalidCart::CODE, "cart.invalid");
    assert_eq!(error.code(), InvalidCart::CODE);
    assert_eq!(error.violations(), Some(&issues));
    assert!(error.args().is_empty());
}

#[test]
fn tuple_fields_backtraces_and_internal_fields_never_become_arguments() {
    // This type is not `Serialize`, so an argument of this type would not compile.
    #[derive(Debug)]
    struct Connection;

    #[derive(Debug, Error)]
    enum UpstreamError {
        #[error(NotFound, "missing")]
        Missing(String),
        #[error(Unavailable, "upstream failed")]
        Failed { trace: Backtrace },
        #[error(Internal, "lost {connection:?}")]
        Lost { connection: Connection },
    }

    for error in [
        UpstreamError::Missing("secret".into()),
        UpstreamError::Failed {
            trace: Backtrace::disabled(),
        },
        UpstreamError::Lost {
            connection: Connection,
        },
    ] {
        assert!(error.args().is_empty(), "{error:?}");
    }
}

// Constants in the caller's scope must not clash with generated bindings in patterns, the
// wrapping helpers, or `From`. (Helper parameters use field names, so a constant named like a
// field still clashes; that is documented.)
#[allow(non_upper_case_globals, dead_code)]
mod caller_constants {
    use std::{io, path::PathBuf};

    const f: u8 = 0;

    const error: u8 = 1;

    const source: u8 = 2;

    const formatter: u8 = 3;

    const args: u8 = 4;

    const value: u8 = 5;

    #[derive(Debug, kelson_error::Error)]
    enum ShadowError {
        #[error(NotFound, "missing {r#type} at {formatter}")]
        Missing { r#type: String, formatter: u32 },
        #[error(Internal, "reading {path:?}")]
        Read {
            path: PathBuf,
            #[source]
            source: io::Error,
        },
        #[error(Internal, "io")]
        Io(#[from] io::Error),
    }

    #[test]
    fn generated_bindings_ignore_constants() {
        let missing = ShadowError::Missing {
            r#type: "x".into(),
            formatter: 1,
        };
        assert_eq!(missing.to_string(), "missing x at 1");
        let missing = kelson_error::Error::from(missing);
        assert_eq!(missing.arg_value::<String>("type").as_deref(), Some("x"));

        let result: io::Result<()> = Err(io::Error::other("disk"));
        let read = result.map_err(ShadowError::read("a.txt")).unwrap_err();
        assert!(read.to_string().contains("a.txt"));

        let converted = ShadowError::from(io::Error::other("disk"));
        assert!(matches!(converted, ShadowError::Io(_)));
    }
}
