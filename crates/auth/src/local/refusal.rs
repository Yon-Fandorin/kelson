use std::{error::Error, fmt};

#[cfg(doc)]
use super::LocalGate;

/// Reason why [`LocalGate::check`] refused a request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Refusal {
    /// Request target with an authority.
    Target,

    /// TCP peer that is not a loopback address.
    Peer,

    /// Host that is missing, repeated or malformed, or names neither the listener nor a proxied
    /// origin. Without an Origin, a port in the Host of a proxied origin has to be that origin's.
    Host,

    /// Host that names the listener on a request with a proxied origin in Origin or with a
    /// forwarding header, as after a proxy that replaced Host. Only a gate with proxied origins
    /// reports it.
    RewrittenHost,

    /// Origin that is repeated or malformed, or is not an origin that Host names.
    Origin,

    /// Request without an Origin that `Sec-Fetch-Site` marks as sent by another origin, other
    /// than a link or redirect to a page. Without an Origin, a repeated or unknown `Sec-Fetch-Site`
    /// is refused too.
    CrossSite,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Target => "the request target has an authority",
            Self::Peer => "the peer is not a loopback address",
            Self::Host => "Host names no address of this service",
            Self::RewrittenHost => {
                "Host names the listener on a request with a proxied Origin or a forwarding header"
            },
            Self::Origin => "Origin does not name the address that Host names",
            Self::CrossSite => "Sec-Fetch-Site is invalid or disallowed for this request",
        })
    }
}

impl Error for Refusal {}
