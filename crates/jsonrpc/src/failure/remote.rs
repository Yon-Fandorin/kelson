//! Classifies remote failures, restores negotiated error data, and controls disclosure.

use std::{borrow::Cow, error::Error as StdError, fmt, iter, time::Duration};

use kelson_error::{Args, Code, CodeInfo, CodedError, Kind, is_valid_code, register_error};
use serde::de::{DeserializeOwned, value::MapDeserializer};
use serde_json::Value;

use crate::JsonRpcError;

/// A peer failure. Display and Debug omit peer-controlled text and data.
///
/// [`CodedError`] gives the local classification that a service reports to its caller.
/// Overload and unavailability become [`Kind::Unavailable`], a missed deadline stays
/// [`Kind::DeadlineExceeded`], and every other failure becomes [`Kind::Internal`].
/// Only [`Kind::Unavailable`] keeps a negotiated retry hint. Use [`Self::peer_kind`],
/// [`Self::peer_code`] and [`Self::peer_retry_after`] to inspect the peer's own values.
#[derive(Clone)]
pub struct RemoteError {
    error: JsonRpcError,
    negotiated: bool,
}

impl RemoteError {
    /// Classifies an external response using only the numeric code.
    #[must_use]
    pub fn external(error: JsonRpcError) -> Self {
        Self {
            error,
            negotiated: false,
        }
    }

    /// Enables interpretation of standard kelson data after negotiation.
    #[must_use]
    pub fn kelson(error: JsonRpcError) -> Self {
        Self {
            error,
            negotiated: true,
        }
    }

    /// Returns the upstream kind before crossing the local service boundary.
    #[must_use]
    pub fn peer_kind(&self) -> Kind {
        match self.error.code {
            -32601 => Kind::Unimplemented,
            // JSON-RPC's parse, invalid-request, and invalid-params codes and gRPC's
            // `OUT_OF_RANGE` all mean a malformed request or an out-of-range value.
            -32700 | -32600 | -32602 | 11 => Kind::InvalidArgument,
            number => Kind::ALL
                .iter()
                .copied()
                .find(|kind| i64::from(kind.grpc_code()) == number)
                .unwrap_or(Kind::Internal),
        }
    }

    /// Returns a well-formed application code from a negotiated peer.
    #[must_use]
    pub fn peer_code(&self) -> Option<Code<'_>> {
        let name = self.data()?.get("code")?.as_str()?;

        is_valid_code(name).then(|| Code::new(name))
    }

    /// Returns the peer's minimum retry delay, if supplied after negotiation.
    #[must_use]
    pub fn peer_retry_after(&self) -> Option<Duration> {
        self.data()?
            .get("retry_after_ms")?
            .as_u64()
            .map(Duration::from_millis)
    }

    /// Decodes the application error as a Serde enum tagged with `code`
    /// and `args` as content. A field can use the server's type when that type
    /// can deserialize the JSON it serializes to. The exception is a value
    /// nested more than 64 arrays and objects deep, which arrives as a string
    /// of JSON, as [`Args`] describes. Unit variants can omit `args`. A
    /// struct variant needs the object even if all its fields are optional.
    ///
    /// Returns `None` if [`Self::peer_code`] is absent or `T` rejects the data.
    /// A variant marked `#[serde(other)]` can accept unknown codes.
    #[must_use]
    pub fn restore<T: DeserializeOwned>(&self) -> Option<T> {
        // Serde buffers content that precedes the tag and loses support for
        // 128-bit fields. Visit the tag first regardless of JSON map order.
        let code = Value::from(self.peer_code()?.as_str());
        let args = self.data()?.get("args").map(|args| ("args", args));
        let fields = iter::once(("code", &code)).chain(args);

        T::deserialize(MapDeserializer::new(fields)).ok()
    }

    /// Returns the unmodified JSON-RPC error, including potentially private data.
    /// Forward it only if the recipient may see the entire response.
    #[must_use]
    pub fn propagate(self) -> JsonRpcError {
        self.error
    }

    fn data(&self) -> Option<&Value> {
        self.error.data.as_ref().filter(|_| self.negotiated)
    }
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "remote call failed ({})", self.error.code)
    }
}

impl fmt::Debug for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteError")
            .field("peer_kind", &self.peer_kind())
            .finish_non_exhaustive()
    }
}

impl StdError for RemoteError {}

#[register_error]
impl CodedError for RemoteError {
    fn code(&self) -> Code<'static> {
        self.kind().default_code()
    }

    fn kind(&self) -> Kind {
        match self.peer_kind() {
            Kind::ResourceExhausted | Kind::Unavailable => Kind::Unavailable,
            Kind::DeadlineExceeded => Kind::DeadlineExceeded,
            _ => Kind::Internal,
        }
    }

    fn args(&self) -> Args {
        Args::new()
    }

    fn public_message(&self) -> Option<Cow<'_, str>> {
        None
    }

    fn retry_after(&self) -> Option<Duration> {
        if self.kind() == Kind::Unavailable {
            self.peer_retry_after()
        } else {
            None
        }
    }

    fn codes() -> &'static [CodeInfo] {
        &[]
    }
}
