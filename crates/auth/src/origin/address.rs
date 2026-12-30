use std::{fmt, net::IpAddr, str::FromStr};

use super::{
    Authority, Host,
    error::{self, InvalidOrigin},
};

/// Scheme, host and port of an HTTP or HTTPS address, such as `https://app.example.org`.
///
/// Parsing ignores the case of the scheme and the host name, fills in the default port and drops
/// one `/` at the end, so `https://App.Example.org:443/` equals `https://app.example.org`.
/// [`Display`](fmt::Display) writes the second form.
///
/// Text with a path, a query, a fragment, a user name or a wildcard is refused, as is a host name
/// outside ASCII: write it in its `xn--` form.
///
/// ```
/// use kelson_auth::Origin;
///
/// let origin: Origin = "https://App.Example.org:443/".parse()?;
/// assert_eq!(origin.to_string(), "https://app.example.org");
/// assert!("https://app.example.org/page".parse::<Origin>().is_err());
/// # Ok::<(), kelson_auth::InvalidOrigin>(())
/// ```
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Origin {
    https: bool,
    host: Host,
    port: u16,
}

impl Origin {
    /// Returns whether the scheme is `https`.
    #[must_use]
    pub fn is_https(&self) -> bool {
        self.https
    }
}

impl FromStr for Origin {
    type Err = InvalidOrigin;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (scheme, rest) = text.split_once("://").ok_or(error::NO_SCHEME)?;
        let https = scheme.eq_ignore_ascii_case("https");
        if !https && !scheme.eq_ignore_ascii_case("http") {
            return Err(error::NO_SCHEME);
        }

        // One `/` at the end is no path, and an address copied from a browser often has it.
        let Authority { host, port } = rest.strip_suffix('/').unwrap_or(rest).parse()?;

        Ok(Self {
            https,
            host,
            port: port.unwrap_or(default_port(https)),
        })
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.https { "https://" } else { "http://" })?;
        match &self.host {
            Host::Name(name) => f.write_str(name)?,
            Host::Ip(IpAddr::V4(address)) => write!(f, "{address}")?,
            Host::Ip(IpAddr::V6(address)) => write!(f, "[{address}]")?,
        }

        if self.port != default_port(self.https) {
            write!(f, ":{}", self.port)?;
        }

        Ok(())
    }
}

impl Authority {
    pub fn into_http_origin(self, port: u16) -> Origin {
        Origin {
            https: false,
            host: self.host,
            port,
        }
    }

    // A proxy can drop or replace the port in Host. Only loopback hosts need a port match here
    // because the port distinguishes services on this computer.
    pub fn names(&self, origin: &Origin) -> bool {
        self.host == origin.host
            && (!self.host.is_loopback()
                || self.port.unwrap_or(default_port(origin.https)) == origin.port)
    }

    // An omitted port does not count as a mismatch.
    pub fn differs_in_port(&self, origin: &Origin) -> bool {
        self.port.is_some_and(|port| port != origin.port)
    }
}

fn default_port(https: bool) -> u16 {
    if https { 443 } else { 80 }
}
