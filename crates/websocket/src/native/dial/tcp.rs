//! Checks for loopback addresses and tries the resolved addresses in order.

use std::{io, net::SocketAddr, time::Duration};

#[cfg(any(target_os = "linux", target_os = "android"))]
use socket2::SockRef;
use tokio::{net::TcpStream, time::timeout};

// Time that one address has to accept the TCP connection before the next one is tried. It leaves
// room for two lost SYN packets, which Linux sends again after one and three seconds.
const ADDRESS_LIMIT: Duration = Duration::from_secs(5);

// Requested threshold for unsent output on a connection with a keep-alive limit. It is far less
// than the few MiB that Linux takes otherwise, and still leaves the kernel something to send while
// the task is not running.
#[cfg(any(target_os = "linux", target_os = "android"))]
const UNSENT_BYTES: u32 = 128 * 1024;

// Returns whether every address stays on this machine. One other address is enough to refuse the
// host, since the connection could go to it.
pub fn all_loopback(addresses: &[SocketAddr]) -> bool {
    addresses.iter().all(|address| address.ip().is_loopback())
}

// Tries each address in turn and returns the first connection, or the failure of the last one.
pub async fn connect_first<T>(
    addresses: &[SocketAddr],
    connect: impl AsyncFn(SocketAddr) -> io::Result<T>,
) -> io::Result<T> {
    let mut failure = io::Error::new(io::ErrorKind::InvalidInput, "the host has no address");
    for &address in addresses {
        match timeout(ADDRESS_LIMIT, connect(address)).await {
            Ok(Ok(connection)) => return Ok(connection),
            Ok(Err(error)) => failure = error,
            Err(late) => failure = late.into(),
        }
    }

    Err(failure)
}

// Opens the TCP connection to one address with TCP_NODELAY set. Without it, a small write can wait
// until the server acknowledges the one before it, which a server may delay by tens of
// milliseconds. A failure to set it leaves the connection slower but usable.
pub async fn connect_address(address: SocketAddr) -> io::Result<TcpStream> {
    let stream = TcpStream::connect(address).await?;
    if let Err(error) = stream.set_nodelay(true) {
        tracing::debug!(
            %error,
            "could not set TCP_NODELAY"
        );
    }

    Ok(stream)
}

// Tries to keep less output in the kernel so that the keep-alive timer sees writes progress.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn limit_unsent_output(stream: &TcpStream) {
    if let Err(error) = SockRef::from(stream).set_tcp_notsent_lowat(UNSENT_BYTES) {
        tracing::debug!(
            %error,
            "cannot limit the unsent output"
        );
    }
}

#[cfg(test)]
mod tests;
