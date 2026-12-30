#[cfg(doc)]
use super::LocalGate;
use crate::Origin;

/// Address of this service that an accepted request named in its Host and any Origin.
///
/// This is not where the request came from. [`Self::Listener`] does not show that the user sits
/// at this computer: a request from another computer can name the listener through a proxy that
/// replaces Host with its address or passes on any Host that a client sends, or through a port
/// forward such as `ssh -L`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Destination {
    /// Listener itself, named as `127.0.0.1`, `[::1]`, `localhost` or its own IP address, with
    /// its port.
    Listener(Origin),

    /// Origin given to [`LocalGate::proxied_origins`].
    ///
    /// Without an Origin header, as on most reads, the scheme comes from that list and not from
    /// the request, and so does the port if Host has none. Of several listed origins that Host then
    /// fits, this is the first `http` one, or else the first one listed. A request sent over `http`
    /// can report an `https` origin, so have the proxy redirect `http` to `https` before you rely
    /// on [`Origin::is_https`].
    Proxied(Origin),
}

impl Destination {
    /// Returns the origin that the request named.
    #[must_use]
    pub fn origin(&self) -> &Origin {
        match self {
            Self::Listener(origin) | Self::Proxied(origin) => origin,
        }
    }
}
