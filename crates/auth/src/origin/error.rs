use std::{error::Error, fmt};

/// Reason why a text is not an [`Origin`](super::Origin).
///
/// It holds no part of the text, which can carry a secret such as a password before the host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidOrigin(&'static str);

pub const NO_SCHEME: InvalidOrigin = InvalidOrigin("expected http:// or https:// before the host");

pub const NO_HOST: InvalidOrigin = InvalidOrigin("expected a host name or an IP address");

pub const NOT_ASCII: InvalidOrigin = InvalidOrigin("write the host name in its ASCII (xn--) form");

pub const HAS_PATH: InvalidOrigin = InvalidOrigin("expected no path, query or fragment");

pub const HAS_USER_NAME: InvalidOrigin = InvalidOrigin("expected no user name");

pub const HAS_WILDCARD: InvalidOrigin = InvalidOrigin("wildcards are not supported");

pub const BAD_PORT: InvalidOrigin = InvalidOrigin("expected a port from 1 to 65535");

impl InvalidOrigin {
    /// Returns the reason in English, for a place that takes only fixed text, such as the reason
    /// of a settings diagnostic.
    #[must_use]
    pub fn reason(&self) -> &'static str {
        self.0
    }
}

impl fmt::Display for InvalidOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl Error for InvalidOrigin {}
