//! The error of installing or updating the subscriber and of shutting down OTLP export.

use std::{error, fmt, io};

#[cfg(feature = "otlp")]
use crate::otlp::SHUTDOWN_TIMEOUT_TEXT;

/// Failure to install or update the subscriber or shut down OTLP export.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// A level or target directive is invalid.
    InvalidLevel {
        /// One-based position in the comma-separated filter.
        directive: usize,
    },

    /// The process already has a global tracing subscriber.
    AlreadyInitialized,

    /// The thread that writes standard error could not start.
    StderrSetup {
        /// The operating system error from starting the writer thread.
        source: io::Error,
    },

    /// The OTLP service name is blank.
    #[cfg(feature = "otlp")]
    InvalidServiceName,

    /// The collector address is not an HTTP or HTTPS URL, or it has credentials, a query
    /// or a fragment.
    #[cfg(feature = "otlp")]
    InvalidOtlpEndpoint,

    /// gRPC export was selected in a build without the `otlp-grpc` feature.
    #[cfg(feature = "otlp")]
    OtlpGrpcUnavailable,

    /// A gRPC collector address has a path, which gRPC requests cannot carry.
    #[cfg(feature = "otlp")]
    OtlpGrpcPath,

    /// An export header name is not a valid HTTP header name. The error omits the name,
    /// which could be a misplaced value.
    #[cfg(feature = "otlp")]
    InvalidOtlpHeaderName,

    /// An export header value holds a character that a header cannot carry.
    #[cfg(feature = "otlp")]
    InvalidOtlpHeaderValue {
        /// Name of the header. Its value is withheld.
        name: String,
    },

    /// An export header is one that the transport sets or reads itself, such as
    /// `content-type`, or over gRPC a name that starts with `grpc-` or ends with `-bin`.
    #[cfg(feature = "otlp")]
    ReservedOtlpHeader {
        /// Name of the header.
        name: String,
    },

    /// The root trace sampling fraction is outside the closed unit interval.
    #[cfg(feature = "otlp")]
    InvalidSampleRatio,

    /// An environment variable conflicts with OTLP configuration.
    #[cfg(feature = "otlp")]
    OtlpEnvironment {
        /// Name of the variable. Its value is withheld.
        variable: &'static str,
    },

    /// A local OTLP component could not start.
    #[cfg(feature = "otlp")]
    OtlpSetup {
        /// Component that failed.
        component: &'static str,

        /// The underlying error, if the component returned one.
        source: Option<Box<dyn error::Error + Send + Sync>>,
    },

    /// At least one provider could not shut down cleanly.
    #[cfg(feature = "otlp")]
    OtlpShutdown {
        /// First failed signal, or `worker` if a shutdown thread
        /// disconnected.
        signal: &'static str,
    },

    /// The shared ten-second shutdown deadline elapsed.
    #[cfg(feature = "otlp")]
    OtlpTimeout,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidLevel { directive } => write!(
                f,
                "invalid log filter at directive {directive}: expected a level or target=level"
            ),
            Self::AlreadyInitialized => {
                f.write_str("a global tracing subscriber is already installed")
            },
            Self::StderrSetup { .. } => f.write_str("could not start the standard error writer"),
            #[cfg(feature = "otlp")]
            Self::InvalidServiceName => f.write_str("OTLP requires a nonblank service name"),
            #[cfg(feature = "otlp")]
            Self::InvalidOtlpEndpoint => f.write_str(
                "expected an HTTP or HTTPS collector URL without credentials, a query or a \
                 fragment, such as http://localhost:4318",
            ),
            #[cfg(feature = "otlp")]
            Self::OtlpGrpcUnavailable => {
                f.write_str("enable the otlp-grpc feature to export OTLP over gRPC")
            },
            #[cfg(feature = "otlp")]
            Self::OtlpGrpcPath => f.write_str(
                "expected a gRPC collector address without a path, such as http://localhost:4317",
            ),
            #[cfg(feature = "otlp")]
            Self::InvalidOtlpHeaderName => f.write_str("an OTLP header name is invalid"),
            #[cfg(feature = "otlp")]
            Self::InvalidOtlpHeaderValue { name } => {
                write!(f, "the value of the OTLP header {name} is invalid")
            },
            #[cfg(feature = "otlp")]
            Self::ReservedOtlpHeader { name } => {
                write!(
                    f,
                    "the transport reserves the OTLP header {name}, so it cannot be set"
                )
            },
            #[cfg(feature = "otlp")]
            Self::InvalidSampleRatio => {
                f.write_str("expected a trace sampling ratio between 0 and 1 inclusive")
            },
            #[cfg(feature = "otlp")]
            Self::OtlpEnvironment { variable } if variable.ends_with("_HEADERS") => write!(
                f,
                "remove {variable} before starting OTLP, and set headers with OtlpConfig::header"
            ),
            #[cfg(feature = "otlp")]
            Self::OtlpEnvironment { variable } => {
                write!(f, "remove or correct {variable} before starting OTLP")
            },
            #[cfg(feature = "otlp")]
            Self::OtlpSetup { component, .. } => write!(f, "could not start OTLP {component}"),
            #[cfg(feature = "otlp")]
            Self::OtlpShutdown { signal } => write!(f, "OTLP shutdown failed for {signal}"),
            #[cfg(feature = "otlp")]
            Self::OtlpTimeout => write!(f, "OTLP shutdown exceeded {SHUTDOWN_TIMEOUT_TEXT}"),
        }
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::StderrSetup { source } => Some(source),
            #[cfg(feature = "otlp")]
            Self::OtlpSetup {
                source: Some(source),
                ..
            } => Some(source.as_ref()),
            _ => None,
        }
    }
}

#[cfg(feature = "otlp")]
pub fn otlp_setup(
    component: &'static str,
    source: impl Into<Box<dyn error::Error + Send + Sync>>,
) -> Error {
    Error::OtlpSetup {
        component,
        source: Some(source.into()),
    }
}
