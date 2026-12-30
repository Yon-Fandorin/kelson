use std::{error::Error as StdError, io, net::Ipv4Addr, time::Duration};

use kelson::{
    Context, TaskError,
    config::{serde::Deserialize, validator::Validate},
};
use kelson_error::Error;
use kelson_jsonrpc::{
    Connection,
    websocket::{Origin, WebSocket},
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};

use crate::methods;

/// WebSocket handshakes from web pages must come from this origin.
const ORIGIN: &str = "http://127.0.0.1:5173";

/// Delay before retrying a failed accept.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);

/// WebSocket handshakes must finish within this duration.
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(5);

/// The server starts shutting down a session when this limit expires.
const SESSION_LIMIT: Duration = Duration::from_secs(30);

/// Settings for the loopback WebSocket listener.
#[derive(Deserialize, Validate)]
#[serde(crate = "kelson::config::serde")]
#[validate(crate = "kelson::config::validator")]
pub struct Listen {
    /// The listener binds to this TCP port on the loopback interface.
    port: u16,
}

#[derive(Debug, Error)]
enum ServerError {
    #[error(Internal, "cannot bind 127.0.0.1:{port}: {source}. Check listen.port")]
    Bind {
        port: u16,
        #[source]
        source: io::Error,
    },
}

/// Serves loopback WebSocket connections until shutdown.
///
/// # Errors
///
/// Returns an error if the listener settings or page origin are invalid,
/// the bind fails or the bound address cannot be read.
pub async fn run(cx: Context) -> Result<(), TaskError> {
    let port = cx.config::<Listen>()?.port;
    let allowed: [Origin; 1] = [ORIGIN.parse()?];
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|source| ServerError::Bind { port, source })?;
    let address = listener.local_addr()?;
    tracing::info!(
        "ws://{address}/ ready. Run cargo run --example client -- {}",
        address.port()
    );

    loop {
        let (stream, _) = tokio::select! {
            biased;
            () = cx.closed() => return Ok(()),
            accepted = listener.accept() => match accepted {
                Ok(connection) => connection,
                Err(error) => {
                    tracing::warn!(%error, "could not accept a connection");
                    // Give the process time to free file descriptors before retrying.
                    sleep(ACCEPT_RETRY).await;
                    continue;
                }
            },
        };

        if let Err(error) = serve(stream, &allowed, &cx).await {
            let error: &(dyn StdError + 'static) = error.as_ref();
            tracing::warn!(error, "connection ended");
        }
    }
}

async fn serve(stream: TcpStream, allowed: &[Origin], cx: &Context) -> Result<(), TaskError> {
    // Without TCP_NODELAY, a small message can wait until the client acknowledges the one before
    // it. A failure to set it only leaves the connection slower.
    if let Err(error) = stream.set_nodelay(true) {
        tracing::debug!(%error, "could not set TCP_NODELAY");
    }

    let socket = tokio::select! {
        biased;
        () = cx.closed() => return Ok(()),
        result = timeout(HANDSHAKE_LIMIT, WebSocket::accept(stream, allowed)) => result??,
    };
    let peer = Connection::from_websocket(socket)?;

    tokio::select! {
        biased;
        () = cx.closed() => {},
        () = sleep(SESSION_LIMIT) => tracing::debug!("session limit reached"),
        result = peer.serve(|message| methods::handle(cx, message)) => {
            if let Err(error) = result {
                tracing::debug!(%error, "peer disconnected");
            }
        }
    }

    peer.shutdown().await?;

    Ok(())
}
