//! Follows the events of a topic over a WebSocket, and connects again when the connection ends.
//!
//! Run `cargo run -p kelson-jsonrpc --example reconnect --features websocket -- URL USER
//! TOKEN_FILE` against a server that supports resumable kelson subscriptions and takes bearer
//! tokens. `USER` is the identity that the tokens in `TOKEN_FILE` belong to. A `wss://` URL also
//! needs `kelson-websocket/tls`. Ctrl+C stops it.
//!
//! [`follow`] is the loop to copy, and [`App`] is what it needs from your application. The loop
//! requires the server to return a nonblank session ID and confirm the requested `from_seq`
//! when it subscribes. If the server has removed records after that sequence, the loop returns
//! the error and your application has to rebuild its state.

use std::{
    env,
    error::Error,
    future::{Future, pending},
    io,
    path::PathBuf,
    pin::{Pin, pin},
    sync::Arc,
    time::Duration,
};

use backon::{BackoffBuilder, ExponentialBuilder};
use kelson_jsonrpc::{
    Connection, ConnectionError, Subscription,
    error::CodedError,
    extension,
    serde_json::Value,
    websocket::{
        Connector, WebSocketError,
        tungstenite::{ClientRequestBuilder, http::Uri},
    },
};
use tokio::{
    fs, signal,
    time::{Instant, error::Elapsed, sleep, timeout},
};

/// Silence after which the connection counts as lost. The client pings after half of it. The loop
/// also waits this long for the answer to its session ping.
///
/// It must be longer than the slowest request of the server, and longer than your largest message
/// needs on your slowest link: 4 MiB at 32 KiB a second takes 128 seconds.
pub const KEEP_ALIVE: Duration = Duration::from_secs(180);

/// Time to connect and to resume or subscribe. The keep-alive limit does not end this wait, since a
/// server whose request handler hangs can still answer pings.
///
/// `Connector::connect` waits up to 5 seconds for each address of a host before it tries the next.
/// Allow that for every address that may not answer, besides the handshake and the upgrade.
pub const ATTEMPT_LIMIT: Duration = Duration::from_secs(30);

/// Time without an event after which the loop pings the session. The ping finds out that another
/// connection has taken the session over. It also makes the server save the time of contact, from
/// which the expiry counts if the server exits abruptly. Keep it well under the session expiry of
/// your server.
pub const PING_INTERVAL: Duration = Duration::from_secs(60);

/// First wait before connecting again. Jitter adds up to the same again to each wait.
pub const MIN_DELAY: Duration = Duration::from_millis(500);

/// Longest wait that failures in a row lead to, before jitter.
pub const MAX_DELAY: Duration = Duration::from_secs(30);

/// Longest `Retry-After` that the loop honors.
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(300);

/// Time that a subscription must last before the waits start from [`MIN_DELAY`] again.
pub const STABLE_AFTER: Duration = Duration::from_secs(60);

const TOPICS: &[&str] = &["orders"];

/// Any error of the loop or of the application.
pub type Failure = Box<dyn Error + Send + Sync>;

/// Position from which to continue processing events. Save it with the changes from each event
/// and load it at startup. Give each running client its own cursor, since two clients that share
/// a session keep taking it from each other.
#[derive(Clone, Debug)]
pub struct Cursor {
    /// Identity that the session and the sequence belong to. Include what your server keys a peer
    /// by, such as the permissions, so that the loop stops when any of it changes instead of
    /// carrying the sequence over.
    pub identity: String,
    /// Session to resume.
    pub session: Option<String>,
    /// Sequence of the last processed event. A new session starts after it. A resumed one starts
    /// after the last acknowledgement that the server got, so if you restore an older cursor, as
    /// from a backup, clear [`Self::session`] or you miss the events in between.
    pub seq: u64,
}

/// Failure to open a connection with [`App::connect`].
///
/// A [`ConnectionError`] converts into it, so `?` works on the calls of the client, and the loop
/// judges that error itself. For any other failure, you say whether to call again. If you get the
/// token over HTTP, return [`Self::Retry`] when the token server could not be reached or answered
/// 429 or 5xx, and [`Self::Stop`] when it refused your credentials.
#[derive(Debug)]
pub enum ConnectError {
    /// The client failed.
    Connection(ConnectionError),
    /// Another call may succeed. The loop logs the error and calls again after its own wait, so
    /// keep secrets out of it. It does not know a `Retry-After` that the token server sent.
    Retry(Failure),
    /// Another call does not help. The loop returns the error.
    Stop(Failure),
}

impl From<ConnectionError> for ConnectError {
    fn from(error: ConnectionError) -> Self {
        Self::Connection(error)
    }
}

/// Application operations that [`follow`] needs.
// `follow` is generic over the application, so its future is `Send` when the futures of these
// methods are.
#[allow(async_fn_in_trait)]
pub trait App {
    /// Opens a connection with a new token, and returns it with the identity that the token
    /// belongs to.
    ///
    /// The loop drops this call when the attempt reaches [`ATTEMPT_LIMIT`] and at shutdown, so do
    /// nothing here that must run to its end, such as using a refresh token that works only once.
    async fn connect(&mut self) -> Result<(String, Connection), ConnectError>;

    /// Saves the cursor. Set a deadline in the application, since shutdown waits for this call.
    async fn save(&mut self, cursor: &Cursor) -> Result<(), Failure>;

    /// Applies an event and saves `cursor`, both or neither, as in one database transaction. The
    /// same event can come again.
    ///
    /// The loop waits for this call without a limit, also at shutdown, and does not ping the
    /// session meanwhile. Limit its time, well under the session expiry of your server.
    async fn process(&mut self, event: Value, cursor: &Cursor) -> Result<(), Failure>;
}

// Why the loop stopped using a connection, or did not get one.
enum Stop {
    // The connection or the server failed.
    Connection(ConnectionError),
    // Another attempt may succeed, whatever `worth_retrying` would say: the session is gone or
    // has moved, or the application says so.
    Retry(Failure),
    // The application failed, so another connection does not help.
    App(Failure),
}

impl From<ConnectionError> for Stop {
    fn from(error: ConnectionError) -> Self {
        Self::Connection(error)
    }
}

impl From<ConnectError> for Stop {
    fn from(error: ConnectError) -> Self {
        match error {
            ConnectError::Connection(error) => Self::Connection(error),
            ConnectError::Retry(error) => Self::Retry(error),
            ConnectError::Stop(error) => Self::App(error),
        }
    }
}

// A wait that takes too long counts as a failed connection.
impl From<Elapsed> for Stop {
    fn from(late: Elapsed) -> Self {
        Self::Connection(WebSocketError::Io(Arc::new(io::Error::from(late))).into())
    }
}

// A connection that receives events.
struct Attached {
    // Dropping the client would close the connection.
    client: Connection,
    events: Subscription,
    // The session, if this connection opened a new one.
    new_session: Option<String>,
}

/// Processes events until `shutdown` completes. Shutdown waits for storage operations to finish.
/// After saving an event the loop waits up to [`KEEP_ALIVE`] to send its acknowledgement.
/// The server may deliver the event again if the write times out.
///
/// # Errors
///
/// Returns an error of the application, and a [`ConnectionError`] that another connection would not
/// fix.
pub async fn follow(
    app: &mut impl App,
    cursor: &mut Cursor,
    shutdown: impl Future<Output = ()>,
) -> Result<(), Failure> {
    let mut shutdown = pin!(shutdown);
    let backoff = ExponentialBuilder::default()
        .with_min_delay(MIN_DELAY)
        .with_max_delay(MAX_DELAY)
        .with_jitter()
        .without_max_times();
    let mut delays = backoff.build();

    loop {
        // The shutdown signal is only taken while waiting: for a connection, for an event, for the
        // answer to a ping and for the next attempt.
        let attempt = tokio::select! {
            biased;
            () = shutdown.as_mut() => return Ok(()),
            attempt = timeout(ATTEMPT_LIMIT, attach(app, cursor)) => attempt,
        };
        let mut subscribed_at = None;
        let stop = match attempt {
            Err(late) => late.into(),
            Ok(Err(stop)) => stop,
            Ok(Ok(attached)) => {
                subscribed_at = Some(Instant::now());
                match consume(app, cursor, attached, shutdown.as_mut()).await {
                    Ok(()) => return Ok(()),
                    Err(stop) => stop,
                }
            },
        };

        let (error, asked): (Failure, _) = match stop {
            Stop::Connection(error) if worth_retrying(&error) => {
                let asked = error.retry_after();

                (error.into(), asked)
            },
            Stop::Connection(error) => return Err(error.into()),
            Stop::Retry(error) => (error, None),
            Stop::App(error) => return Err(error),
        };
        // Every retry waits. The waits only start over after a connection that lasted.
        if subscribed_at.is_some_and(|at| at.elapsed() >= STABLE_AFTER) {
            delays = backoff.build();
        }

        // The server's wait is added to the backoff, so that the jitter still spreads out clients
        // that got the same `Retry-After`.
        let asked = asked.unwrap_or_default().min(MAX_RETRY_AFTER);
        let delay = delays.next().unwrap_or(MAX_DELAY) + asked;
        // `Debug` output of a `ConnectionError` shows the causes on one line, without tokens or
        // message content.
        tracing::warn!(?error, ?delay, "connecting again");

        tokio::select! {
            biased;
            () = shutdown.as_mut() => return Ok(()),
            () = sleep(delay) => {},
        }
    }
}

// Connects, and resumes the saved session or subscribes in a new one. Forgets a session that is
// gone.
async fn attach(app: &mut impl App, cursor: &mut Cursor) -> Result<Attached, Stop> {
    let (identity, mut client) = app.connect().await?;
    // Another identity has its own sessions and must not start from this sequence.
    if identity != cursor.identity {
        return Err(Stop::App("the identity changed".into()));
    }

    let (events, new_session) = match &cursor.session {
        Some(session) => match client.resume(session, extension::initialize()).await {
            // Only `resume` says with this code that the session is gone. `subscribe` uses it for a
            // sequence whose records the server has removed.
            Err(error) if is_invalid_params(&error) => {
                // The next attempt opens a new session after the saved sequence.
                cursor.session = None;

                return Err(Stop::Retry(error.into()));
            },
            resumed => (resumed?, None),
        },
        None => {
            let reply = client.initialize(extension::initialize()).await?;
            let session = reply["session_id"]
                .as_str()
                .filter(|id| !id.trim().is_empty())
                .ok_or(ConnectionError::Protocol)?;
            // Naming the sequence from the first subscription leaves no gap if a reply is lost.
            let events = client.subscribe(TOPICS, Some(cursor.seq)).await?;
            // A server that starts elsewhere would skip events or repeat them without a sign.
            if events.from_seq() != Some(cursor.seq) {
                return Err(ConnectionError::Protocol.into());
            }

            (events, Some(session.to_owned()))
        },
    };

    Ok(Attached {
        client,
        events,
        new_session,
    })
}

// Processes events until the connection ends. Returns `Ok` when `shutdown` completes.
async fn consume(
    app: &mut impl App,
    cursor: &mut Cursor,
    attached: Attached,
    mut shutdown: Pin<&mut impl Future<Output = ()>>,
) -> Result<(), Stop> {
    let Attached {
        client: _client,
        mut events,
        new_session,
    } = attached;
    // The session is saved only now that it has a subscription. Resuming one without it fails.
    if let Some(session) = new_session {
        cursor.session = Some(session);
        app.save(cursor).await.map_err(Stop::App)?;
    }

    loop {
        let received = tokio::select! {
            biased;
            () = shutdown.as_mut() => return Ok(()),
            received = timeout(PING_INTERVAL, events.recv()) => received,
        };
        let Ok(event) = received else {
            // The session may have moved to another connection, which only a ping shows.
            tokio::select! {
                biased;
                () = shutdown.as_mut() => return Ok(()),
                pinged = ping(&events) => pinged?,
            }

            continue;
        };
        let event = event?;
        let seq = event["sequence"].as_str().and_then(|seq| seq.parse().ok());
        let seq = seq.ok_or(ConnectionError::Protocol)?;
        let next = Cursor {
            seq,
            ..cursor.clone()
        };
        app.process(event, &next).await.map_err(Stop::App)?;
        *cursor = next;
        // The server sends the event again until it gets this acknowledgement, so it comes after
        // the application has saved.
        timeout(KEEP_ALIVE, events.ack(seq)).await??;
    }
}

// Pings the session. It is safe to drop a ping that times out or that shutdown cuts short, since
// the connection is not used after that and the server sends unacknowledged events again.
async fn ping(events: &Subscription) -> Result<(), Stop> {
    // The answer may wait behind an event as large as your largest message.
    match timeout(KEEP_ALIVE, events.ping()).await? {
        // This connection no longer holds the session. The next one resumes it, which takes it
        // back, or learns that it is gone.
        Err(error) if is_invalid_params(&error) => Err(Stop::Retry(error.into())),
        pinged => Ok(pinged?),
    }
}

// `is_transient` judges the connection. For a reply, `CodedError::kind` classifies an
// overloaded server as unavailable before `client_retry` decides whether to retry.
fn worth_retrying(error: &ConnectionError) -> bool {
    match error {
        ConnectionError::Remote(remote) => remote.kind().client_retry(),
        error => error.is_transient(),
    }
}

// The example expects -32602 when the server refuses to resume a session or receives a ping
// from a connection that lost the session.
fn is_invalid_params(error: &ConnectionError) -> bool {
    matches!(error, ConnectionError::Remote(remote) if remote.clone().propagate().code == -32602)
}

// The application of this example logs each event and keeps the cursor in memory.
struct Printer {
    url: Uri,
    user: String,
    token_file: PathBuf,
}

impl App for Printer {
    async fn connect(&mut self) -> Result<(String, Connection), ConnectError> {
        // A token expires, so read a new one for each connection.
        let token = fs::read_to_string(&self.token_file)
            .await
            .map_err(|error| ConnectError::Stop(error.into()))?;
        // `Debug` output of a request shows its headers, so do not log it.
        let request = ClientRequestBuilder::new(self.url.clone())
            .with_header("Authorization", format!("Bearer {}", token.trim()));
        let socket = Connector::default()
            .keep_alive_timeout(KEEP_ALIVE)
            .connect(request)
            .await
            .map_err(ConnectionError::from)?;
        let client =
            Connection::from_websocket(socket).map_err(|error| ConnectError::Stop(error.into()))?;

        Ok((self.user.clone(), client))
    }

    async fn save(&mut self, _cursor: &Cursor) -> Result<(), Failure> {
        // Keep the cursor where it survives a restart.
        Ok(())
    }

    async fn process(&mut self, _event: Value, cursor: &Cursor) -> Result<(), Failure> {
        // Apply the event and save the cursor in one transaction here.
        tracing::info!(seq = cursor.seq, "event");

        Ok(())
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Failure> {
    tracing_subscriber::fmt().init();
    let mut args = env::args().skip(1);
    let (Some(url), Some(user), Some(token_file)) = (args.next(), args.next(), args.next()) else {
        return Err("expected the arguments URL USER TOKEN_FILE".into());
    };
    let mut app = Printer {
        url: url.parse()?,
        user: user.clone(),
        token_file: token_file.into(),
    };
    // Load the saved cursor here. Sequence 0 asks for every record, which a server that has
    // removed some refuses. With such a server, start at a sequence that its API returns, such as
    // the current end of its log.
    let mut cursor = Cursor {
        identity: user,
        session: None,
        seq: 0,
    };
    let shutdown = async {
        if signal::ctrl_c().await.is_err() {
            pending::<()>().await;
        }
    };

    follow(&mut app, &mut cursor, shutdown).await
}
