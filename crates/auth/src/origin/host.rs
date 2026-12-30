use std::{net::IpAddr, str::FromStr, sync::Arc};

use super::error::{InvalidOrigin, NO_HOST};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Host {
    // Host names are stored in lowercase.
    Name(Arc<str>),

    Ip(IpAddr),
}

// This byte limit applies to one DNS label.
const MAX_LABEL: usize = 63;

// The byte limit for a DNS name excludes the final dot.
const MAX_NAME: usize = 253;

impl Host {
    pub fn is_loopback(&self) -> bool {
        match self {
            Self::Name(name) => &**name == "localhost",
            Self::Ip(address) => address.is_loopback(),
        }
    }
}

// Reads a name or an IPv4 address. An IPv6 address comes in brackets, which `Authority` reads.
impl FromStr for Host {
    type Err = InvalidOrigin;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        // A browser reads a name whose last label is a number, such as `127.1` or `0x7f.1`, as
        // an IPv4 address and sends it in the dotted form, so take only that form.
        let last = name.rsplit('.').next().unwrap_or_default();
        let hex = last
            .strip_prefix("0x")
            .or_else(|| last.strip_prefix("0X"))
            .is_some_and(|digits| digits.bytes().all(|byte| byte.is_ascii_hexdigit()));
        if hex || (!last.is_empty() && last.bytes().all(|byte| byte.is_ascii_digit())) {
            let address = name.parse::<IpAddr>().ok().ok_or(NO_HOST)?;

            return Ok(Self::Ip(address));
        }

        let is_label = |label: &str| {
            (1..=MAX_LABEL).contains(&label.len())
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        };

        if name.len() > MAX_NAME || !name.split('.').all(is_label) {
            return Err(NO_HOST);
        }

        Ok(Self::Name(name.to_ascii_lowercase().into()))
    }
}
