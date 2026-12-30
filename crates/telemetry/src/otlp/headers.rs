//! Checks OTLP request headers and marks their values as sensitive.

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

use crate::{Error, error::otlp_setup};

// Headers that frame the request or its connection. Another value would break the export.
const TRANSPORT_HEADERS: [&str; 11] = [
    "connection",
    "content-encoding",
    "content-length",
    "content-type",
    "host",
    "keep-alive",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

// Leave room for the headers that the SDK and transport add to each request.
const TRANSPORT_HEADER_SLOTS: usize = 8;

// Marks every value as sensitive, so that HTTP libraries do not print it.
pub fn header_map(headers: &[(String, String)]) -> Result<HeaderMap, Error> {
    let full = |source| otlp_setup("header map", source);

    let mut map = HeaderMap::new();
    for (name, value) in headers {
        let Ok(parsed) = HeaderName::from_bytes(name.as_bytes()) else {
            return Err(Error::InvalidOtlpHeaderName);
        };

        if TRANSPORT_HEADERS.contains(&parsed.as_str()) {
            return Err(Error::ReservedOtlpHeader { name: name.clone() });
        }

        let Ok(mut value) = HeaderValue::from_str(value) else {
            return Err(Error::InvalidOtlpHeaderValue { name: name.clone() });
        };

        value.set_sensitive(true);
        map.try_insert(parsed, value).map_err(full)?;
    }

    if !map.is_empty() {
        map.try_reserve(TRANSPORT_HEADER_SLOTS).map_err(full)?;
    }

    Ok(map)
}

pub fn check_grpc_headers(headers: &[(String, String)]) -> Result<(), Error> {
    // gRPC keeps `grpc-` names for itself and reads the value of a `-bin` name as base64.
    for (name, _) in headers {
        let lowercase = name.to_ascii_lowercase();
        if lowercase.starts_with("grpc-") || lowercase.ends_with("-bin") {
            return Err(Error::ReservedOtlpHeader { name: name.clone() });
        }
    }

    Ok(())
}
