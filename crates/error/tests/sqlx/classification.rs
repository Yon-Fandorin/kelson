//! Checks the kind and retry policy of SQLx errors.

use std::{io, sync::Arc};

use kelson_error::{Error, Kind, RenderContext, Renderer, Retry};
use sqlx::error::{DatabaseError, ErrorKind};

use super::fixture::Failed;

#[test]
fn classifies_sqlx_errors() {
    let missing = Error::from(sqlx::Error::RowNotFound);
    assert_eq!(missing.kind(), Kind::NotFound);
    assert!(missing.is::<sqlx::Error>());

    for unreachable in [
        sqlx::Error::PoolTimedOut,
        sqlx::Error::PoolClosed,
        sqlx::Error::Io(io::Error::other("connection reset")),
    ] {
        let case = format!("{unreachable:?}");
        assert_eq!(Error::from(unreachable).kind(), Kind::Unavailable, "{case}");
    }

    assert_eq!(
        Error::from(sqlx::Error::Protocol("x".into())).kind(),
        Kind::Internal
    );
}

#[test]
fn classifies_database_errors_by_their_category() {
    let categories = [
        (
            Failed(|| ErrorKind::ForeignKeyViolation, None),
            Kind::FailedPrecondition,
            Retry::Never,
        ),
        (
            Failed(|| ErrorKind::NotNullViolation, None),
            Kind::Internal,
            Retry::Never,
        ),
        // The driver's category takes precedence over a conflicting SQLSTATE.
        (
            Failed(|| ErrorKind::CheckViolation, Some("40001")),
            Kind::Internal,
            Retry::Never,
        ),
        (
            Failed(|| ErrorKind::ExclusionViolation, None),
            Kind::FailedPrecondition,
            Retry::Never,
        ),
        (
            Failed(|| ErrorKind::Other, None),
            Kind::Internal,
            Retry::Backoff,
        ),
    ];
    for (failed, kind, retry) in categories {
        let category = failed.kind();
        let error = Error::from(sqlx::Error::Database(Box::new(failed)));
        assert_eq!(error.kind(), kind, "{category:?}");
        assert_eq!(error.handler_retry(), retry, "{category:?}");

        let rendered = Renderer::new().render(&error, &RenderContext::new());
        assert_eq!(rendered.status, kind.http_status(), "{category:?}");
    }
}

#[test]
fn classifies_database_errors_by_sqlstate() {
    for (code, kind) in [
        ("08006", Kind::Unavailable),
        ("08007", Kind::Unavailable),
        ("08P01", Kind::Internal),
        ("53300", Kind::Unavailable),
        ("53400", Kind::Unavailable),
        ("57P01", Kind::Unavailable),
        ("57P02", Kind::Unavailable),
        ("57P03", Kind::Unavailable),
        ("40001", Kind::Aborted),
        ("40P01", Kind::Aborted),
        ("40003", Kind::Internal),
        ("57014", Kind::Internal),
        ("57P04", Kind::Internal),
        ("531", Kind::Internal), // SQLite reports SQLITE_CONSTRAINT_COMMITHOOK as 531.
        ("080060", Kind::Internal),
    ] {
        let failed = Failed(|| ErrorKind::Other, Some(code));
        let error = Error::from(sqlx::Error::Database(Box::new(failed)));
        assert_eq!(error.kind(), kind, "{code}");
        assert_eq!(error.handler_retry(), Retry::Backoff, "{code}");
    }
}

#[test]
fn a_shared_or_boxed_error_keeps_its_kind() {
    let shared = Error::from(Arc::new(sqlx::Error::RowNotFound));
    assert_eq!(shared.kind(), Kind::NotFound);

    let boxed = Error::from(Box::new(sqlx::Error::PoolTimedOut));
    assert_eq!(boxed.kind(), Kind::Unavailable);
}
