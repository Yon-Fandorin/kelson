//! Handwritten `CodedError` implementations. A generic one cannot register, but explicit and
//! transparent conversions preserve its code.

#![cfg(feature = "derive")]

use std::{borrow::Cow, error::Error as StdError, fmt, marker::PhantomData};

use kelson_error::{Args, Code, CodeInfo, CodedError, Error, Kind, Retry, Violation, Violations};

#[derive(Debug)]
struct Busy<T>(PhantomData<T>);

impl<T> fmt::Display for Busy<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("busy")
    }
}

impl<T: fmt::Debug> StdError for Busy<T> {}

impl<T: fmt::Debug + Send + Sync + 'static> CodedError for Busy<T> {
    fn code(&self) -> Code<'static> {
        Code::new("busy.now")
    }

    fn kind(&self) -> Kind {
        Kind::Unavailable
    }

    fn args(&self) -> Args {
        Args::new()
    }

    fn public_message(&self) -> Option<Cow<'_, str>> {
        Some("busy".into())
    }

    fn codes() -> &'static [CodeInfo] {
        const CODES: &[CodeInfo] = &[CodeInfo::new("busy.now", Kind::Unavailable, "busy")];

        CODES
    }
}

#[derive(Debug, kelson_error::Error)]
enum WrapperError {
    #[error(transparent)]
    Inner(Busy<u8>),
}

#[test]
fn conversions_keep_the_code() {
    let result: Result<(), _> = Err(Busy::<u8>(PhantomData));
    #[cfg(feature = "testkit")]
    kelson_error::assert_code!(result.as_ref(), "busy.now");
    assert_eq!(
        result.map_err(Error::from_coded).unwrap_err().code(),
        "busy.now"
    );

    let wrapped = Error::from(WrapperError::Inner(Busy(PhantomData)));
    assert_eq!(wrapped.code(), "busy.now");
    assert_eq!(wrapped.kind(), Kind::Unavailable);
}

#[test]
fn methods_left_out_follow_the_kind() {
    let direct = Error::from_coded(Busy::<u8>(PhantomData));
    let wrapped = Error::from(WrapperError::Inner(Busy(PhantomData)));
    for (conversion, error) in [("direct", direct), ("wrapped", wrapped)] {
        assert_eq!(error.status(), 503, "{conversion}");
        assert_eq!(error.handler_retry(), Retry::Backoff, "{conversion}");
    }
}

// An error that returns a success status and values an internal error must not expose.
#[derive(Debug)]
struct Careless(Kind, Violations);

impl fmt::Display for Careless {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("careless")
    }
}

impl StdError for Careless {}

impl CodedError for Careless {
    fn code(&self) -> Code<'static> {
        Code::new("careless.failed")
    }

    fn kind(&self) -> Kind {
        self.0
    }

    fn args(&self) -> Args {
        let mut args = Args::new();
        args.insert("tenant", "private");

        args
    }

    fn public_message(&self) -> Option<Cow<'_, str>> {
        Some("private".into())
    }

    fn help(&self) -> Option<Cow<'_, str>> {
        Some("private".into())
    }

    fn violations(&self) -> Option<&Violations> {
        Some(&self.1)
    }

    fn status(&self) -> u16 {
        200
    }

    fn codes() -> &'static [CodeInfo] {
        &[]
    }
}

#[test]
fn an_internal_implementation_exposes_no_public_values() {
    let mut violations = Violations::new();
    violations.push(Violation::new("/private", "validation.private"));
    let error = Error::from_coded(Careless(Kind::Internal, violations));

    assert!(error.args().is_empty());
    assert_eq!(error.public_message(), None);
    assert_eq!(error.help(), None);
    assert_eq!(error.violations(), None);
}

#[test]
fn a_status_outside_400_to_599_falls_back_to_the_kind() {
    let error = Error::from_coded(Careless(Kind::NotFound, Violations::new()));
    assert_eq!(error.status(), 404);
}
