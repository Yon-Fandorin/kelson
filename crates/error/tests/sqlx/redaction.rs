//! Checks which database details appear in logs, records and responses.

use std::{
    error::Error as StdError,
    fmt, io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use kelson_error::{Error, Kind, RenderContext, Renderer};
use sqlx::error::{DatabaseError, ErrorKind};

use super::fixture::Failed;

const CONFLICT: Failed = Failed(|| ErrorKind::UniqueViolation, Some("23505"));
const SUMMARY: &str = "database error: UniqueViolation (23505)";

#[test]
fn database_details_stay_in_the_operator_record() {
    let boxed: Box<dyn DatabaseError> = Box::new(CONFLICT);
    let shared: Arc<dyn DatabaseError> = Arc::new(CONFLICT);
    for cause in [Error::from(boxed), Error::from(shared.clone())] {
        assert_eq!(cause.to_string(), SUMMARY);
        assert_eq!(cause.to_record().causes, [CONFLICT.message()]);
    }

    let boxed: Box<dyn DatabaseError> = Box::new(CONFLICT);
    let in_box: Arc<dyn StdError + Send + Sync> = Arc::new(boxed);
    let in_arc: Arc<dyn StdError + Send + Sync> = Arc::new(shared.clone());
    for driver in [in_box, in_arc] {
        let error = Error::from(driver);
        assert_eq!(format!("{error:#}"), SUMMARY);
    }

    let wrapped = Error::from(io::Error::other(shared.clone()));
    assert_eq!(format!("{wrapped:#}"), SUMMARY);
    let twice = Error::from(io::Error::other(io::Error::other(shared)));
    assert_eq!(format!("{twice:#}"), SUMMARY);

    let error = Error::from(sqlx::Error::Database(Box::new(CONFLICT)));
    assert_eq!(error.kind(), Kind::AlreadyExists);
    assert_eq!(error.to_string(), SUMMARY);
    let error = error.context("creating account");
    assert!(
        error
            .to_record()
            .causes
            .iter()
            .any(|cause| cause.contains(CONFLICT.message()))
    );

    let renderer = Renderer::new();
    let rendered = renderer.render(&error, &RenderContext::new());
    for text in [
        format!("{error:#}"),
        format!("{error:?}"),
        format!("{error:#?}"),
        renderer.http_body(&rendered).to_string(),
    ] {
        assert!(!text.contains("private@example.com"), "{text}");
    }
}

#[test]
fn wrappers_that_repeat_the_driver_message_are_summarized_together() {
    let database = sqlx::Error::Database(Box::new(CONFLICT));
    let error = Error::from(sqlx::Error::Decode(Box::new(database)));
    assert_eq!(error.to_string(), SUMMARY);

    let error = error.context("reading order");
    assert_eq!(format!("{error:#}"), format!("reading order: {SUMMARY}"));
    assert!(!format!("{error:?}").contains(CONFLICT.message()));
    assert!(!format!("{error:#?}").contains(CONFLICT.message()));
    assert!(error.to_record().causes[0].contains(CONFLICT.message()));
}

#[test]
fn logs_format_only_the_sources_they_checked() {
    #[derive(Debug)]
    struct ChangingSource {
        seen: AtomicBool,
        database: sqlx::Error,
    }

    impl fmt::Display for ChangingSource {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("wrapper")
        }
    }

    impl StdError for ChangingSource {
        fn source(&self) -> Option<&(dyn StdError + 'static)> {
            self.seen
                .swap(true, Ordering::Relaxed)
                .then_some(&self.database)
        }
    }

    let error = Error::from(ChangingSource {
        seen: AtomicBool::new(false),
        database: sqlx::Error::Database(Box::new(CONFLICT)),
    });
    assert_eq!(format!("{error:#}"), "wrapper");
    assert_eq!(format!("{error:#}"), SUMMARY);
}
