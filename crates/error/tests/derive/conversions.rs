//! Direct, registered and boxed conversions of derived errors.

use std::{error::Error as StdError, io};

use kelson_error::{Error, Kind, Retry};

use super::fixtures::OrderError;

#[test]
fn boxed_and_direct_conversions_preserve_the_same_metadata_and_source() {
    let order = || OrderError::AlreadyShipped {
        order_id: "o-2".into(),
    };

    let direct = Error::from_coded(order());
    assert_eq!(
        direct.public_message(),
        Some("order o-2 is already shipped")
    );
    assert_eq!(direct.help(), Some("cancel shipment o-2 first"));
    assert_eq!(
        direct.arg_value::<String>("order_id").as_deref(),
        Some("o-2")
    );
    for error in [Error::from(order()), Error::from_boxed(Box::new(order()))] {
        assert_eq!(error.to_record(), direct.to_record());
        assert_eq!(error.help(), direct.help());
        assert!(error.is::<OrderError>());
    }

    let unknown = Error::from_boxed(Box::new(io::Error::other("disk full")));
    assert_eq!(unknown.kind(), Kind::Internal);
    assert!(unknown.is::<io::Error>());
}

#[test]
fn boxing_a_coded_error_keeps_the_registered_type_and_cause() {
    let error = Error::from(OrderError::Storage {
        order_id: "o-3".into(),
        source: io::Error::other("disk full"),
    });
    let boxed: Box<dyn StdError + Send + Sync> = error.into();
    assert!(boxed.is::<OrderError>());
    assert_eq!(boxed.source().unwrap().to_string(), "disk full");
    assert_eq!(Error::from_boxed(boxed).code(), OrderError::STORAGE);
}

#[test]
fn question_mark_converts_into_a_plain_boxed_error() {
    fn load() -> kelson_error::Result<()> {
        Err(OrderError::AlreadyShipped {
            order_id: "o-5".into(),
        }
        .into())
    }

    fn run() -> Result<(), Box<dyn StdError>> {
        load()?;

        Ok(())
    }

    assert!(run().unwrap_err().is::<OrderError>());
}

#[test]
fn boxing_an_error_with_context_keeps_its_code_and_contexts() {
    let error = Error::from(OrderError::AlreadyShipped {
        order_id: "o-4".into(),
    })
    .context("loading order")
    .context("cancelling");
    let record = error.to_record();
    let boxed: Box<dyn StdError + Send + Sync> = error.into();

    let error = Error::from_boxed(boxed);

    assert_eq!(error.code(), OrderError::ALREADY_SHIPPED);
    assert_eq!(error.to_record(), record);
}

#[test]
fn unregistered_box_requires_explicit_conversion_for_the_inner_code() {
    fn propagate(result: Result<(), Box<OrderError>>) -> kelson_error::Result<()> {
        result?;

        Ok(())
    }

    let lookup = || {
        Err(Box::new(OrderError::AlreadyShipped {
            order_id: "o-2".into(),
        }))
    };

    let implicit = propagate(lookup()).unwrap_err();
    assert_eq!(implicit.kind(), Kind::Internal);
    assert_eq!(implicit.code(), "kelson.internal");
    assert_eq!(implicit.handler_retry(), Retry::Backoff);
    assert!(implicit.public_message().is_none());
    assert!(implicit.args().is_empty());
    assert!(implicit.is::<Box<OrderError>>());

    let explicit = lookup().map_err(|err| Error::from_boxed(err)).unwrap_err();
    assert_eq!(explicit.code(), OrderError::ALREADY_SHIPPED);
    assert_eq!(explicit.handler_retry(), Retry::Never);
    assert!(explicit.is::<OrderError>());
}
