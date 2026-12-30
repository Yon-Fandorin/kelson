use std::{net::Ipv6Addr, str::FromStr};

use super::{
    Host,
    error::{self, InvalidOrigin},
};

// A Host header or an origin supplies the host and optional port.
#[derive(Debug)]
pub struct Authority {
    // IPv6 addresses have no brackets here.
    pub host: Host,

    // The port is `None` if the text omits it.
    pub port: Option<u16>,
}

impl FromStr for Authority {
    type Err = InvalidOrigin;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if !text.is_ascii() {
            return Err(error::NOT_ASCII);
        }

        if text.contains(['/', '\\', '?', '#']) {
            return Err(error::HAS_PATH);
        }

        if text.contains('@') {
            return Err(error::HAS_USER_NAME);
        }

        if text.contains('*') {
            return Err(error::HAS_WILDCARD);
        }

        let (host, port) = if let Some(rest) = text.strip_prefix('[') {
            let (address, rest) = rest.split_once(']').ok_or(error::NO_HOST)?;
            let address = address.parse::<Ipv6Addr>().ok().ok_or(error::NO_HOST)?;
            let port = match rest {
                "" => None,
                _ => Some(rest.strip_prefix(':').ok_or(error::NO_HOST)?),
            };

            (Host::Ip(address.into()), port)
        } else {
            let (name, port) = match text.split_once(':') {
                Some((name, port)) => (name, Some(port)),
                None => (text, None),
            };

            (name.parse()?, port)
        };

        Ok(Self {
            host,
            port: port.map(parse_port).transpose()?,
        })
    }
}

fn parse_port(text: &str) -> Result<u16, InvalidOrigin> {
    // `u16` also reads a leading `+`.
    text.parse()
        .ok()
        .filter(|&port| port != 0 && !text.starts_with('+'))
        .ok_or(error::BAD_PORT)
}
