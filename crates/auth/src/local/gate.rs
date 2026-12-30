use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
};

use http::{HeaderMap, Method, header};

use super::{
    Destination, Refusal,
    browser::{check_without_origin, withholds_own_origin},
};
use crate::{
    headers::single,
    origin::{Authority, Host, Origin},
};

/// Gate for HTTP requests that reach a loopback listener, directly or through a reverse proxy on
/// this computer.
///
/// [`Self::check`] refuses a request whose Host and Origin do not name one address of this
/// service, such as a write from a page of another site or a request of a DNS rebinding page. It
/// does not identify the caller: a program that reaches the listener, or a proxy in front of it,
/// can send any headers. So this check is no login: authenticate users separately.
#[derive(Clone, Debug)]
pub struct LocalGate {
    address: SocketAddr,
    proxied: Vec<Origin>,
}

impl LocalGate {
    /// Creates a gate from the listener's actual `local_addr()` after binding.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] for a non-loopback address
    /// or an unassigned port.
    pub fn new(listener: SocketAddr) -> io::Result<Self> {
        if !listener.ip().is_loopback() || listener.port() == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a bound loopback listener",
            ));
        }

        Ok(Self {
            address: listener,
            proxied: Vec::new(),
        })
    }

    /// Also accepts requests that a reverse proxy on this computer forwards for these origins.
    ///
    /// A later call adds to them. They are addresses of this service, not a CORS allow list of
    /// other sites.
    ///
    /// Have the proxy pass on the Host that the browser sent, for your own names only. One that
    /// puts the address of the listener there, as nginx does by default, makes forwarded requests
    /// look like requests to the listener. With any origin listed, [`Self::check`] refuses such a
    /// request if it has a forwarding header (`Forwarded`, `Via`, `X-Real-IP` or
    /// `X-Forwarded-*`) or one of these origins in Origin. Any other such request is checked
    /// as a request to the listener, so one without Origin, such as an address typed in a browser,
    /// a read from a page of yours or a request of another program, can pass as
    /// [`Destination::Listener`].
    ///
    /// A Host names a listed origin by its host name, since proxies often drop the port. On
    /// `localhost` and loopback addresses the port counts too, and a Host without one names the
    /// default port of the origin's scheme. On other hosts, a port that Host does have must be the
    /// origin's only if the request has no Origin. An Origin has to match in scheme, host and port.
    ///
    /// The listener takes precedence. On port 80, `Host: localhost` names the listener even
    /// when you list `https://localhost`.
    #[must_use]
    pub fn proxied_origins(mut self, origins: impl IntoIterator<Item = Origin>) -> Self {
        self.proxied.extend(origins);

        self
    }

    /// Returns the address of this service that the request names.
    ///
    /// Pass the actual TCP peer and the request. The gate leaves the body unread.
    /// The request target must have no [authority](http::Uri::authority). Most HTTP/2
    /// requests have one, so the gate refuses them.
    /// The peer must be a loopback address. Host and any Origin must name the same address.
    ///
    /// The listener answers to `127.0.0.1`, `[::1]`, `localhost` and its own IP address, with
    /// its port, which a request may leave out if it is 80. Its origins use `http`. The other
    /// addresses are those of [`Self::proxied_origins`]. Listed origins that one Host names, as
    /// that method tells, count as one address here.
    ///
    /// Without Origin, `Sec-Fetch-Site` may be absent or have a single value of `same-origin`
    /// or `none`. A `GET` with `same-site` or `cross-site` also passes if it opens a whole page
    /// with `Sec-Fetch-Mode: navigate` and `Sec-Fetch-Dest: document`. A single `Origin: null` with
    /// a single `Sec-Fetch-Site: same-origin` counts as no Origin, which lets a page served with
    /// `Referrer-Policy: no-referrer` post its forms.
    ///
    /// So a request that passed has had its Origin checked if it has one other than `null`. On a
    /// write or a WebSocket upgrade that only your pages should make, you can also refuse a request
    /// without an Origin header, which browsers send there but leave out of most reads. This is no
    /// login, since a program can send any Origin.
    ///
    /// Do not change state when answering a `GET`: a page of another site can send a user to any
    /// `GET` here, and through an `http` proxied origin it can send one in other ways. A program
    /// that sends requests to addresses others give it can reach every route, a `POST` included.
    ///
    /// # Errors
    ///
    /// Returns the first [`Refusal`]. A target with an authority gives [`Refusal::Target`]
    /// before the gate checks the peer or headers.
    pub fn check<B>(
        &self,
        peer: SocketAddr,
        request: &http::Request<B>,
    ) -> Result<Destination, Refusal> {
        if request.uri().authority().is_some() {
            return Err(Refusal::Target);
        }

        if !peer.ip().is_loopback() {
            return Err(Refusal::Peer);
        }

        let headers = request.headers();
        let host: Authority = single(headers, header::HOST)
            .and_then(|host| host.parse().ok())
            .ok_or(Refusal::Host)?;
        let origin = if headers.contains_key(header::ORIGIN) && !withholds_own_origin(headers) {
            let sent = single(headers, header::ORIGIN).ok_or(Refusal::Origin)?;

            Some(sent.parse().map_err(|_| Refusal::Origin)?)
        } else {
            None
        };

        if self.is_listener(&host) {
            self.check_listener(host, origin, request.method(), headers)
                .map(Destination::Listener)
        } else {
            self.check_proxied(&host, origin, request.method(), headers)
                .map(Destination::Proxied)
        }
    }

    fn is_listener(&self, authority: &Authority) -> bool {
        let is_own_name = match &authority.host {
            Host::Name(name) => &**name == "localhost",
            Host::Ip(address) => {
                *address == self.address.ip()
                    || *address == IpAddr::V4(Ipv4Addr::LOCALHOST)
                    || *address == IpAddr::V6(Ipv6Addr::LOCALHOST)
            },
        };

        is_own_name && authority.port.unwrap_or(80) == self.address.port()
    }

    fn check_listener(
        &self,
        host: Authority,
        origin: Option<Origin>,
        method: &Method,
        headers: &HeaderMap,
    ) -> Result<Origin, Refusal> {
        // A proxy that replaces Host makes a request from outside name the listener. Without
        // proxied origins no proxy is expected, and a development tool may add these headers.
        if !self.proxied.is_empty() && is_forwarded(headers) {
            return Err(Refusal::RewrittenHost);
        }

        let listener = host.into_http_origin(self.address.port());
        match origin {
            Some(origin) if origin == listener => {},
            Some(origin) if self.proxied.contains(&origin) => return Err(Refusal::RewrittenHost),
            Some(_) => return Err(Refusal::Origin),
            None => check_without_origin(method, headers)?,
        }

        Ok(listener)
    }

    fn check_proxied(
        &self,
        host: &Authority,
        origin: Option<Origin>,
        method: &Method,
        headers: &HeaderMap,
    ) -> Result<Origin, Refusal> {
        let named = || self.proxied.iter().filter(|listed| host.names(listed));
        if named().next().is_none() {
            return Err(Refusal::Host);
        }

        match origin {
            Some(origin) if named().any(|listed| *listed == origin) => Ok(origin),
            Some(_) => Err(Refusal::Origin),
            None => {
                // A page that DNS leads past the proxy to this computer sends no Origin on a
                // read, but its Host has the port that it used. One Host can name several listed
                // origins, and `http` promises less than `https`.
                let listed = named()
                    .filter(|listed| !host.differs_in_port(listed))
                    .min_by_key(|listed| listed.is_https())
                    .ok_or(Refusal::Host)?;
                check_without_origin(method, headers)?;

                Ok(listed.clone())
            },
        }
    }
}

fn is_forwarded(headers: &HeaderMap) -> bool {
    headers.keys().any(|name| {
        matches!(name.as_str(), "forwarded" | "via" | "x-real-ip")
            || name.as_str().starts_with("x-forwarded-")
    })
}
