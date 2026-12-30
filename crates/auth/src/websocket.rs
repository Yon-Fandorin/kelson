use http::{HeaderMap, header};

use crate::{Origin, headers::single};

/// Checks the Origin of a request against trusted page origins.
///
/// A request with an Origin header passes only if it has exactly one and that one is in
/// `allowed`, compared as [`Origin`] values. An Origin that does not parse, such as `null`, is
/// refused.
///
/// A request without an Origin header passes only if it has a single
/// `Upgrade: websocket` header. Browsers send Origin on every WebSocket
/// upgrade, so such a request does not come from a web page. A WebSocket over
/// HTTP/2 has no `Upgrade` header and needs an Origin.
///
/// This function does not restrict the socket peer, and a program that is not
/// a browser can send any headers or leave Origin out, so authenticate the
/// caller separately.
///
/// [`LocalGate::check`](crate::LocalGate::check) checks each non-`null` Origin against Host.
/// If that policy suffices, skip this check. If every supplied Origin must match your list,
/// call this function too. It always refuses `Origin: null`.
#[must_use]
pub fn allows_origin(headers: &HeaderMap, allowed: &[Origin]) -> bool {
    if !headers.contains_key(header::ORIGIN) {
        return is_websocket_upgrade(headers);
    }

    single(headers, header::ORIGIN)
        .and_then(|origin| origin.parse().ok())
        .is_some_and(|origin| allowed.contains(&origin))
}

// Returns whether there is exactly one `Upgrade` header and it says `websocket`, in any letter
// case.
fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    single(headers, header::UPGRADE)
        .is_some_and(|protocol| protocol.eq_ignore_ascii_case("websocket"))
}
