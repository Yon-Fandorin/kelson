//! Deprecated error types. The code that the macros write must not warn about them.

#![deny(deprecated)]

use std::{borrow::Cow, error::Error as StdError, fmt};

use kelson_error::{Args, Code, CodeInfo, CodedError, Error, Kind, register_error};

#[deprecated]
#[derive(Debug, Error)]
enum Old {
    #[error(NotFound, "old error")]
    Missing,
}

#[derive(Debug, Error)]
enum Current {
    #[error(Internal, "current error")]
    Old(
        #[from]
        #[allow(deprecated)]
        Old,
    ),
}

#[deprecated]
#[derive(Debug)]
struct Manual;

#[allow(deprecated)]
impl fmt::Display for Manual {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("manual error")
    }
}

#[allow(deprecated)]
impl StdError for Manual {}

#[register_error]
#[allow(deprecated)]
impl CodedError for Manual {
    fn code(&self) -> Code<'static> {
        Code::new("deprecated.manual")
    }

    fn kind(&self) -> Kind {
        Kind::Unavailable
    }

    fn args(&self) -> Args {
        Args::new()
    }

    fn public_message(&self) -> Option<Cow<'_, str>> {
        None
    }

    fn codes() -> &'static [CodeInfo] {
        &[]
    }
}

#[test]
#[allow(deprecated)]
fn deprecated_errors_convert_as_others_do() {
    assert_eq!(Error::from(Old::Missing).kind(), Kind::NotFound);
    assert_eq!(Error::from(Manual).kind(), Kind::Unavailable);

    let current = Current::from(Old::Missing);
    assert!(current.source().unwrap().is::<Old>());
}
