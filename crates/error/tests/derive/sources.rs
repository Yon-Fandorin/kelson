//! Error sources, transparent wrappers and generated wrapping helpers.

use std::{error::Error as StdError, io, time::Duration};

use kelson_error::{Error, Kind, Retry};

use super::fixtures::{ExportError, OrderError, PaymentError};

#[test]
fn transparent_conversion_forwards_metadata() {
    let error: OrderError = PaymentError::Timeout {
        after: Duration::from_secs(3),
    }
    .into();
    let error = Error::from(error);
    assert_eq!(error.code(), PaymentError::TIMEOUT);
    assert_eq!(error.handler_retry(), Retry::Never);
    assert_eq!(error.status(), 502);
    assert_eq!(error.kind(), Kind::Unavailable);
    assert_eq!(error.retry_after(), Some(Duration::from_secs(3)));
    assert_eq!(error.to_string(), "payment provider timed out");
}

#[test]
fn transparent_errors_forward_the_inner_source_once() {
    #[derive(Debug, Error)]
    enum WriteError {
        #[error(Internal, "write failed")]
        Write(#[source] io::Error),
    }

    #[derive(Debug, Error)]
    enum SaveError {
        #[error(transparent)]
        Write(#[from] WriteError),
    }

    let inner = WriteError::Write(io::Error::other("disk full"));
    let error = Error::from(SaveError::from(inner));
    assert_eq!(error.to_record().causes, ["write failed", "disk full"]);
}

#[derive(Debug, Error)]
enum BoxedError {
    #[error(Internal, "wrapped")]
    Wrapped(#[from] Box<dyn StdError + Send + Sync>),
}

#[test]
fn a_boxed_trait_object_field_is_reported_as_the_source() {
    let error = BoxedError::from(Box::<dyn StdError + Send + Sync>::from("inner"));
    assert_eq!(
        error.source().map(ToString::to_string).as_deref(),
        Some("inner")
    );
}

#[derive(Debug, Error)]
enum RequestError {
    #[error(Internal, "request failed")]
    Failed(#[source] Error),
}

#[test]
fn a_kelson_source_keeps_context_and_the_original_error() {
    let inner = Error::from(io::Error::other("disk full"))
        .context("writing")
        .context("saving order");
    let error = Error::from(RequestError::Failed(inner));

    assert_eq!(
        format!("{error:#}"),
        "request failed: saving order: writing: disk full"
    );
    assert_eq!(
        error.to_record().causes,
        ["request failed", "saving order: writing", "disk full"]
    );
    assert!(error.source_chain().last().unwrap().is::<io::Error>());
}

#[test]
fn a_kelson_source_without_context_can_be_downcast_directly() {
    let error = RequestError::Failed(Error::from(io::Error::other("disk full")));
    assert!(error.source().unwrap().is::<io::Error>());
}

// Each source spells `Option` another way, which is what these tests are about.
#[allow(unused_qualifications, clippy::absolute_paths)]
#[derive(Debug, Error)]
enum DaemonError {
    #[error(Unavailable, "{name} did not start")]
    Start {
        name: String,
        source: Option<io::Error>,
    },
    #[error(Internal, "stop failed")]
    Stop(#[source] std::option::Option<Box<dyn StdError + Send + Sync>>),
    #[error(Internal, "reload failed")]
    Reload {
        #[source]
        cause: core::option::Option<Error>,
    },
}

#[allow(unused_qualifications, clippy::absolute_paths)]
#[derive(Debug, Error)]
#[error(Internal, "flush failed", code = "cache.flush")]
struct FlushError {
    source: ::core::option::Option<io::Error>,
}

#[test]
fn an_absent_optional_source_is_no_source() {
    let errors: [Box<dyn StdError>; 4] = [
        Box::new(DaemonError::Start {
            name: "db".into(),
            source: None,
        }),
        Box::new(DaemonError::Stop(None)),
        Box::new(DaemonError::Reload { cause: None }),
        Box::new(FlushError { source: None }),
    ];

    for error in errors {
        assert!(error.source().is_none(), "{error:?}");
    }
}

#[test]
fn a_present_optional_source_is_the_cause_with_its_type_and_context() {
    let start = DaemonError::Start {
        name: "db".into(),
        source: Some(io::Error::other("refused")),
    };
    assert!(start.source().unwrap().is::<io::Error>());

    let stop = DaemonError::Stop(Some(Box::new(io::Error::other("busy"))));
    assert!(stop.source().unwrap().is::<io::Error>());

    let flush = FlushError {
        source: Some(io::Error::other("disk full")),
    };
    assert!(flush.source().unwrap().is::<io::Error>());

    let cause = Error::from(io::Error::other("no file")).context("reading settings");
    let reload = Error::from(DaemonError::Reload { cause: Some(cause) });
    assert_eq!(
        reload.to_record().causes,
        ["reload failed", "reading settings", "no file"]
    );
}

#[test]
fn an_absent_source_ends_the_cause_chain_of_the_common_error() {
    let error = Error::from(DaemonError::Start {
        name: "db".into(),
        source: None,
    });
    assert_eq!(error.arg_value::<String>("name").as_deref(), Some("db"));
    assert!(error.args().get("source").is_none());
    assert_eq!(error.to_record().causes, ["db did not start"]);
    assert_eq!(format!("{error:#}"), "db did not start");
    assert!(!format!("{error:?}").contains("Caused by"), "{error:?}");

    let boxed = error.into_boxed_dyn_error();
    assert!(boxed.is::<DaemonError>());
    assert!(boxed.source().is_none());
}

#[test]
fn from_on_an_optional_source_converts_the_type_inside() {
    #[derive(Debug, Error)]
    enum ReadError {
        #[error(Internal, "read failed")]
        Io(#[from] Option<io::Error>),
    }

    fn read() -> Result<(), ReadError> {
        Err(io::Error::other("disk full"))?;

        Ok(())
    }

    let ReadError::Io(cause) = read().unwrap_err();
    assert_eq!(cause.unwrap().to_string(), "disk full");
}

#[test]
fn a_wrapping_helper_takes_the_type_inside_an_optional_source() {
    let error = Err::<(), _>(io::Error::other("refused"))
        .map_err(DaemonError::start("db"))
        .unwrap_err();
    assert!(matches!(
        error,
        DaemonError::Start {
            source: Some(_),
            ..
        }
    ));
}

#[test]
fn an_optional_source_type_can_be_supplied_by_a_macro() {
    macro_rules! define_error {
        ($ty:ty) => {
            #[derive(Debug, Error)]
            enum SyncError {
                #[error(Internal, "sync failed")]
                Failed(#[from] $ty),
            }
        };
    }

    define_error!(Option<io::Error>);
    let error = SyncError::from(io::Error::other("offline"));
    assert!(error.source().unwrap().is::<io::Error>());
}

#[test]
fn wrapping_helpers_are_visible_and_take_fields_in_declaration_order() {
    let error = Err::<(), _>(io::Error::other("disk full"))
        .map_err(ExportError::rename("old", "new"))
        .unwrap_err();
    assert_eq!(error.to_string(), "rename old to new failed");
}
