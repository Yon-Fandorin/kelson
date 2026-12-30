use http::{HeaderMap, HeaderName, Method, header};

use super::Refusal;
use crate::headers::single;

const SEC_FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");

const SEC_FETCH_MODE: HeaderName = HeaderName::from_static("sec-fetch-mode");

const SEC_FETCH_DEST: HeaderName = HeaderName::from_static("sec-fetch-dest");

// Returns whether a page of the address that the request names withheld its Origin. Under
// `Referrer-Policy: no-referrer` its form posts send `Origin: null`, and `Sec-Fetch-Site`, which no
// page can set, still says which page asked.
pub fn withholds_own_origin(headers: &HeaderMap) -> bool {
    single(headers, header::ORIGIN) == Some("null")
        && single(headers, SEC_FETCH_SITE) == Some("same-origin")
}

// Browsers send Origin with every write and every WebSocket upgrade, so a request without it is a
// read or comes from a program, most of which can send any Origin. On a read, `Sec-Fetch-Site`
// tells which page asked.
pub fn check_without_origin(method: &Method, headers: &HeaderMap) -> Result<(), Refusal> {
    if !headers.contains_key(SEC_FETCH_SITE) {
        return Ok(());
    }

    // A link or redirect replaces the whole page, which the other site cannot read.
    let opens_page = *method == Method::GET
        && single(headers, SEC_FETCH_MODE) == Some("navigate")
        && single(headers, SEC_FETCH_DEST) == Some("document");

    match single(headers, SEC_FETCH_SITE) {
        Some("same-origin" | "none") => Ok(()),
        Some("same-site" | "cross-site") if opens_page => Ok(()),
        _ => Err(Refusal::CrossSite),
    }
}
