//! Checks the collector address and recognizes local hosts.

use std::net::IpAddr;

use reqwest::Url;

use crate::Error;

pub fn parse_endpoint(endpoint: &str) -> Result<Url, Error> {
    // Check the original text before URL parsing can normalize the authority.
    let invalid = Error::InvalidOtlpEndpoint;
    let Some(("http" | "https", rest)) = endpoint.split_once("://") else {
        return Err(invalid);
    };

    let authority = rest
        .split_once('/')
        .map_or(rest, |(authority, _)| authority);
    if authority.is_empty()
        || authority.contains(['@', '%'])
        || authority.ends_with(':')
        || rest.contains(['\\', '?', '#'])
        || rest.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(invalid);
    }

    let Ok(url) = Url::parse(endpoint) else {
        return Err(invalid);
    };

    if url.port() == Some(0) {
        return Err(invalid);
    }

    Ok(url)
}

pub fn is_local(host: &str) -> bool {
    let address = host.trim_start_matches('[').trim_end_matches(']');

    host == "localhost"
        || host.ends_with(".localhost")
        || address.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}
