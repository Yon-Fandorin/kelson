//! Accepts TCP connections and drains them when admission closes.

use std::{net::SocketAddr, num::NonZeroUsize, pin::pin, sync::Arc, time::Duration};

use axum::{
    Router,
    serve::{Listener, ListenerExt, TapIo},
};
use hyper::rt::Timer;
use hyper_util::{
    rt::{TokioExecutor, TokioIo, TokioTimer},
    server::conn::auto::Builder,
    service::TowerToHyperService,
};
use kelson_lifecycle::Handle;
use tokio::{
    net::TcpStream,
    sync::{Semaphore, watch},
};
use tower::ServiceExt;

const DEFAULT_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// Limits applied by the listener and its connection tasks.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Time to read each set of HTTP/1 request headers.
    pub header_read_timeout: Option<Duration>,
    /// Number of concurrent HTTP connections on this listener.
    pub max_connections: Option<NonZeroUsize>,
    /// Whether to close new connections when all slots are in use.
    pub close_when_full: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            header_read_timeout: Some(DEFAULT_HEADER_READ_TIMEOUT),
            max_connections: None,
            close_when_full: false,
        }
    }
}

pub async fn run(
    listener: impl Listener<Io = TcpStream, Addr = SocketAddr>,
    router: Router,
    lifecycle: Handle,
    limits: Limits,
) {
    let mut listener = with_nodelay(listener);
    let timer = TokioTimer::new();
    // Hyper adds the timeout to the clock without checking for overflow.
    let timeout = limits
        .header_read_timeout
        .filter(|&delay| timer.now().checked_add(delay).is_some());
    let mut builder = Builder::new(TokioExecutor::new());
    builder.http1().timer(timer).header_read_timeout(timeout);

    let slots = limits
        .max_connections
        .map(|max| Arc::new(Semaphore::new(max.get().min(Semaphore::MAX_PERMITS))));
    let mut make_service = router.into_make_service_with_connect_info::<SocketAddr>();
    let mut closed = pin!(lifecycle.closed());
    let connections = watch::Sender::new(());
    loop {
        let mut slot = None;
        if !limits.close_when_full
            && let Some(slots) = &slots
        {
            tokio::select! {
                biased;
                () = &mut closed => break,
                Ok(permit) = slots.clone().acquire_owned() => slot = Some(permit),
            }
        }

        let (stream, peer) = tokio::select! {
            biased;
            () = &mut closed => break,
            accepted = listener.accept() => accepted,
        };

        if limits.close_when_full
            && let Some(slots) = &slots
        {
            let Ok(permit) = slots.clone().try_acquire_owned() else {
                tracing::debug!(%peer, "closing connection at the listener's limit");
                continue;
            };

            slot = Some(permit);
        }

        let Ok(service) = (&mut make_service).oneshot(peer).await;
        let service = TowerToHyperService::new(service);
        let builder = builder.clone();
        // Each task watches admission itself so dropping the server leaves it running.
        let lifecycle = lifecycle.clone();
        let active = connections.subscribe();
        tokio::spawn(async move {
            let io = TokioIo::new(stream);
            let mut connection = pin!(builder.serve_connection_with_upgrades(io, service));
            let result = tokio::select! {
                () = lifecycle.closed() => {
                    connection.as_mut().graceful_shutdown();

                    connection.await
                }
                result = &mut connection => result,
            };

            if let Err(error) = result {
                tracing::trace!(%peer, %error, "failed to serve connection");
            }

            // An upgrade ends the HTTP task even while the WebSocket stays open.
            drop(slot);
            drop(active);
        });
    }

    drop(listener);
    connections.closed().await;
}

// Sets TCP_NODELAY on each connection. A failure only leaves the connection slower, so it is
// still served.
fn with_nodelay<L: Listener<Io = TcpStream>>(
    listener: L,
) -> TapIo<L, impl FnMut(&mut TcpStream) + Send + 'static> {
    listener.tap_io(|stream| {
        if let Err(error) = stream.set_nodelay(true) {
            tracing::debug!(target: "kelson_http::http", %error, "could not set TCP_NODELAY");
        }
    })
}

#[cfg(test)]
mod tests;
