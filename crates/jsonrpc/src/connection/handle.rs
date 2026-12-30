use std::{fmt, io, process::ExitStatus};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
#[cfg(all(
    feature = "ipc",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
use tokio::process::ChildStderr;

use super::{CallStream, ConnectionBuilder, Subscription, call_stream, subscription};
use crate::{
    ConnectionError, Disconnect, Id, Incoming, JsonRpcError, Message, RawJson, TryRecvError,
    connection::{ReplyMode, Session},
    extension,
};

/// A JSON-RPC connection that matches replies to concurrent calls from either peer.
/// Share it by reference.
///
/// Up to 256 calls can wait for a reply. Once there is room to send it, a
/// further one fails with [`ConnectionError::Busy`]. Peer requests and
/// notifications, subscription events and what arrives for each
/// [`Self::call_stream`] wait in queues of 1024 messages. [`ConnectionBuilder`]
/// changes both numbers. Memory bounds the queues too. Requests, notifications
/// and events share 64 MiB, and all call streams share another 64 MiB. An empty
/// queue takes one message whatever its size. Messages that the application
/// does not take keep their part of the memory.
///
/// On NDJSON connections, `ConnectionBuilder::wait_when_full` pauses reads until
/// there is room, holding up later replies too. By default, a queue that has
/// no room for a message, by number or by memory, has the following effects.
///
/// - A peer request is refused with JSON-RPC error code 8, the gRPC number of `RESOURCE_EXHAUSTED`,
///   which a kelson caller may retry. If the error reply with the original ID exceeds the message
///   limit, the request goes unanswered. The connection stays open. It ends with
///   [`ConnectionError::Overflow`] when another refusal or cancellation finds 1024 of them, or 64
///   MiB, still waiting to be written to a peer that does not read.
/// - A notification is dropped until the first [`Self::recv`], [`Self::try_recv`] or
///   [`Self::serve`]. From then on it ends the connection with [`ConnectionError::Overflow`], so
///   that the receiver learns of the gap. If the `recv` queue has no room for `kelson/cancel`, the
///   connection drops it even after the first call.
/// - A subscription event ends the connection with [`ConnectionError::Overflow`].
/// - A progress item, or a notification in a [call stream](Self::call_stream) to a peer without the
///   extensions, fails its own call with [`ConnectionError::StreamOverflow`], also when what waits
///   in other streams holds the memory.
///
/// Dropping the connection requests shutdown in the background. A [`Subscription`]
/// taken from it then ends with the error that ended the connection, which is
/// [`ConnectionError::Closed`] unless the connection had already failed, and so does
/// a [`CallStream`] whose reply has not arrived. An attached child still gets its
/// exit timeout while the runtime runs.
/// Await [`Self::shutdown`] before reusing a file or port that the child holds.
pub struct Connection {
    session: Session,
}

impl Connection {
    /// Returns a builder for a connection with non-default settings.
    pub fn builder() -> ConnectionBuilder {
        ConnectionBuilder::default()
    }

    /// Sends a request, waits for its matching response and parses the result as `T`.
    ///
    /// `params` serializes to an object or an array. Pass `()`, or any other value that
    /// serializes to `null`, to send none. Name your own type for the result, [`Value`] or
    /// [`RawJson`] to take any result, or [`IgnoredAny`](serde::de::IgnoredAny) to drop it.
    /// Dropping this future discards late replies and requests cancellation on a negotiated
    /// connection if queue space permits.
    ///
    /// ```no_run
    /// use kelson_jsonrpc::{Connection, ConnectionError, serde_json::{Value, json}};
    /// use serde::{Deserialize, Serialize};
    ///
    /// #[derive(Serialize)]
    /// struct GetOrder {
    ///     id: u64,
    /// }
    ///
    /// #[derive(Deserialize)]
    /// struct Order {
    ///     total: u64,
    /// }
    ///
    /// # async fn run(client: Connection) -> Result<(), ConnectionError> {
    /// let order: Order = client.call("order.get", GetOrder { id: 42 }).await?;
    /// let any: Value = client.call("order.get", json!({ "id": 42 })).await?;
    /// let status: Value = client.call("status", ()).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the peer failure, a validation or capacity error, or the
    /// terminal connection error. A result that does not match `T` is
    /// [`ConnectionError::Protocol`]; the peer has run the request by then, and the connection
    /// stays open. `kelson/*` requires negotiation. Use [`Self::subscribe`] for subscription
    /// management.
    pub async fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        params: impl Serialize,
    ) -> Result<T, ConnectionError> {
        self.session.check_open()?;
        self.check_method(method)?;
        let result = self
            .session
            .request(method, call_params(params)?, ReplyMode::Call)
            .await?;

        // The error leaves out the message of `serde`, which can quote the result.
        result.parse().map_err(|_| ConnectionError::Protocol)
    }

    /// Sends a request and returns a [`CallStream`], which gives what the peer sends before its
    /// reply and then the reply. The stream does not borrow the connection, so you can answer
    /// the peer with [`Self::respond`], send notifications and make calls while reading it.
    /// Keep the connection until you have read the stream.
    ///
    /// What the stream gets depends on the peer:
    ///
    /// - With the extensions, which [`Self::initialize`] and [`Self::resume`] turn on, it gets the
    ///   progress of this call, as `kelson/progress` notifications whose params hold the `item`.
    ///   Requests and other notifications from the peer still go to [`Self::recv`] and
    ///   [`Self::serve`].
    /// - Without the extensions, the stream gets every request and notification that the connection
    ///   reads from the time it starts sending the request until the reply, even those unrelated to
    ///   the call. What it read before stays with `recv` and `serve`, also while the request waits
    ///   in the send queue. On a native transport, a message that had arrived but was not read yet
    ///   goes to the stream. Only one such stream can be open at a time. Answer its requests, since
    ///   nothing else gets them. If you negotiate while the stream is open, it keeps taking the
    ///   requests and the other notifications until its reply.
    ///
    /// Either way, nothing that arrives after the reply reaches the stream. Requests and
    /// notifications go to `recv` from then on.
    ///
    /// This example assumes that [`Self::initialize`] has enabled the extensions.
    ///
    /// ```no_run
    /// use kelson_jsonrpc::Connection;
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize)]
    /// #[serde(tag = "method", content = "params")]
    /// enum Update {
    ///     #[serde(rename = "kelson/progress")]
    ///     Progress { item: String },
    /// }
    ///
    /// # async fn run(client: Connection) -> Result<(), Box<dyn std::error::Error>> {
    /// let mut stream = client.call_stream("report.write", ()).await?;
    /// while let Some(message) = stream.recv().await? {
    ///     if let Some(Update::Progress { item }) = message.parse()? {
    ///         println!("{item}");
    ///     }
    /// }
    /// let pages: u32 = stream.reply()?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns a validation or capacity error, or the terminal connection error. Returns
    /// [`ConnectionError::AlreadyStreaming`] for a second stream to a peer without the extensions.
    /// `kelson/*` requires negotiation. Subscription management is reserved for
    /// [`Self::subscribe`]. A peer that refuses the call says so through [`CallStream::reply`].
    pub async fn call_stream(
        &self,
        method: &str,
        params: impl Serialize,
    ) -> Result<CallStream, ConnectionError> {
        self.session.check_open()?;
        self.check_method(method)?;

        call_stream::open(&self.session, method, call_params(params)?).await
    }

    /// Sends a notification. On native transports this waits for a local flush. In a browser it
    /// returns when the browser accepts the message, even if `bufferedAmount` is still positive.
    ///
    /// `notification` holds the method name and the params, such as a variant of an enum with
    /// `#[serde(tag = "method", content = "params")]`. See [`Message::notification`].
    ///
    /// ```no_run
    /// use kelson_jsonrpc::{Connection, ConnectionError};
    /// use serde::Serialize;
    ///
    /// #[derive(Serialize)]
    /// #[serde(tag = "method", content = "params", rename_all = "snake_case")]
    /// enum Event {
    ///     Closed { session: u32 },
    /// }
    ///
    /// # async fn run(client: Connection) -> Result<(), ConnectionError> {
    /// client.notify(&Event::Closed { session: 1 }).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns a validation or connection error. `kelson/*` requires negotiation.
    /// Subscription management is reserved for [`Self::subscribe`].
    pub async fn notify<T: Serialize + ?Sized>(
        &self,
        notification: &T,
    ) -> Result<(), ConnectionError> {
        // A connection that has ended reports that before anything about the notification.
        self.session.check_open()?;
        let message = Message::notification(notification)?;
        if let Message::Notification { method, .. } = &message {
            self.check_method(method)?;
        }

        self.session.send(message).await
    }

    /// Waits for the connection to end and returns the first recorded cause.
    /// If it has already ended, this returns immediately. Any number of callers
    /// can wait without taking messages from [`Self::recv`].
    ///
    /// With `ConnectionBuilder::wait_when_full`, keep draining the queues so the
    /// driver can read to the end of the input.
    ///
    /// ```
    /// # async fn can_reconnect(client: &kelson_jsonrpc::Connection) -> bool {
    /// let end = client.on_disconnect().await;
    ///
    /// end.peer_close_code() != Some(1008) && end.error().is_transient()
    /// # }
    /// ```
    pub async fn on_disconnect(&self) -> Disconnect {
        self.session.on_disconnect().await
    }

    /// Receives a peer request or notification. Read it with [`Incoming::parse`].
    /// Only requests need a [reply](Self::respond). Cancelling the wait leaves the
    /// message for the next receiver.
    ///
    /// By default, before the first call of this method, [`Self::try_recv`] or [`Self::serve`], a
    /// notification that finds no room is dropped, and you cannot tell later that it is
    /// missing. From that call on, keep receiving, because such a notification
    /// then ends the connection. A `kelson/cancel` that finds no room is still dropped.
    /// With `ConnectionBuilder::wait_when_full`, NDJSON reads pause in all these cases.
    ///
    /// A [call stream](Self::call_stream) to a peer without the extensions takes new messages
    /// from the start of its request write until the reply.
    ///
    /// # Errors
    ///
    /// Returns `ConnectionError::StderrNotTaken` if the child's piped stderr is still
    /// with the connection. Reports a terminal connection error after draining queued messages.
    pub async fn recv(&self) -> Result<Incoming, ConnectionError> {
        self.session.recv().await
    }

    /// Takes the next peer request or notification without waiting for one.
    ///
    /// This shares the queue and the overflow policy of [`Self::recv`]. Even a call that
    /// returns [`TryRecvError::Empty`] starts receiving, so keep reading from then on.
    /// On a single-threaded runtime or in a browser, await something between calls, or the
    /// connection gets no chance to read.
    ///
    /// # Errors
    ///
    /// Returns [`TryRecvError::Empty`] if nothing is ready yet. While a [`Self::recv`] or
    /// [`Self::serve`] is pending, even in the same task, you can get `Empty` although a
    /// message is queued or the connection has ended.
    /// Returns [`TryRecvError::Connection`] for any error that [`Self::recv`] would report.
    pub fn try_recv(&self) -> Result<Incoming, TryRecvError> {
        self.session.try_recv()
    }

    /// Replies once to a peer request, echoing the peer's ID.
    ///
    /// # Errors
    ///
    /// Returns a validation or connection error if the response cannot be sent.
    pub async fn respond<R: Serialize>(
        &self,
        id: Id,
        reply: Result<R, JsonRpcError>,
    ) -> Result<(), ConnectionError> {
        self.session.check_open()?;
        let message = match reply {
            Ok(result) => Message::Success {
                id,
                result: RawJson::new(&result)?,
            },
            Err(error) => Message::Failure { id, error },
        };

        self.session.send(message).await
    }

    /// Negotiates extensions. Pass [`extension::initialize`] with any extra
    /// application fields. To restore a subscription use [`Self::resume`].
    /// Supplying a saved session ID here does not install an event receiver.
    /// A plain `call("initialize", ...)` never enables extensions.
    ///
    /// If you cancel after sending the request, the server may already have
    /// bound the session to the connection. The connection stays in plain mode.
    /// Start again on a fresh connection.
    ///
    /// # Errors
    ///
    /// Returns [`ConnectionError::Unsupported`] for incompatible parameters or
    /// responses and [`ConnectionError::AlreadyNegotiated`] after successful
    /// negotiation. Call errors leave the connection in plain mode.
    pub async fn initialize(&mut self, params: Value) -> Result<Value, ConnectionError> {
        if self.session.negotiated() {
            return Err(ConnectionError::AlreadyNegotiated);
        }

        if !extension::supports_kelson(&params) {
            return Err(ConnectionError::Unsupported);
        }

        let reply: Value = self.call(extension::INITIALIZE, params).await?;
        if !extension::supports_kelson(&reply) {
            return Err(ConnectionError::Unsupported);
        }

        self.session.enable_extensions();

        Ok(reply)
    }

    /// Restores a subscription on a fresh connection. Pass the session ID
    /// returned by the original [`Self::initialize`] and fresh initialize
    /// parameters, including any authentication fields. Events start after
    /// the last acknowledgement the server persisted. Expect redelivery.
    ///
    /// If the server allows a new connection to take over a session, the
    /// previous connection may still be processing an event that also arrives here.
    ///
    /// # Errors
    ///
    /// Returns [`ConnectionError::Unsupported`] for incompatible parameters or
    /// responses, as [`Self::initialize`] does, [`ConnectionError::Protocol`] for an
    /// empty or whitespace-only ID, [`ConnectionError::AlreadyNegotiated`] on an
    /// already negotiated connection and [`ConnectionError::AlreadySubscribed`] while
    /// another resume is in progress. Once setup starts, failure or
    /// cancellation closes the connection. The server must confirm
    /// the ID and an active subscription, or the call returns
    /// [`ConnectionError::Protocol`]. A session has no active subscription after
    /// [`Subscription::unsubscribe`], or if its connection was lost before the
    /// server received the subscribe request.
    ///
    /// A refusal is [`ConnectionError::Remote`]. Read the server's error code with
    /// [`RemoteError::propagate`](crate::RemoteError::propagate).
    pub async fn resume(
        &self,
        session_id: &str,
        params: Value,
    ) -> Result<Subscription, ConnectionError> {
        subscription::resume(&self.session, session_id, params).await
    }

    /// Subscribes to a nonempty set of topics. `from_seq` requests a
    /// starting cursor if supported by the server. Only one subscription
    /// can be active. Cancelling during setup closes the connection.
    ///
    /// With `None`, a server may start at the current end of its log. If you
    /// must not miss events, pass `Some` on the first subscription. If the reply
    /// is lost and the server saved the position, use [`Self::resume`].
    ///
    /// # Errors
    ///
    /// Returns [`ConnectionError::Unsupported`] before negotiation,
    /// [`ConnectionError::Protocol`] for no topics or an empty one and
    /// [`ConnectionError::AlreadySubscribed`] while another subscription is active or
    /// being set up. Otherwise returns the error of the call, such as
    /// [`ConnectionError::Remote`] if the server refuses the request.
    pub async fn subscribe(
        &self,
        topics: &[&str],
        from_seq: Option<u64>,
    ) -> Result<Subscription, ConnectionError> {
        self.require_extensions()?;

        subscription::subscribe(&self.session, topics, from_seq).await
    }

    /// Waits for the direct child without closing stdin or interrupting the connection.
    /// Returns `None` immediately for a connection without a child.
    ///
    /// You can wait before taking stderr or after a call fails because the child exited.
    /// Concurrent waits, later waits and [`Self::shutdown`] return the same status.
    /// Cancelling a wait leaves the connection and the status available.
    ///
    /// Use [`tokio::time::timeout`] to set a deadline. The child may wait for stdin
    /// to close or block on a pipe that nobody reads. When the driver reads EOF
    /// on stdout, it closes stdin and starts shutdown. If the child keeps running
    /// past the grace period, the connection kills it.
    ///
    /// ```no_run
    /// # async fn status(client: &kelson_jsonrpc::Connection) -> Result<(), Box<dyn std::error::Error>> {
    /// use std::time::Duration;
    /// use tokio::time::timeout;
    ///
    /// if let Some(status) = timeout(Duration::from_secs(5), client.wait_child()).await?? {
    ///     println!("child exited with {status}");
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error if the driver stops before reporting the status or reaping fails.
    #[cfg(all(
        feature = "ipc",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    pub async fn wait_child(&self) -> io::Result<Option<ExitStatus>> {
        self.session.wait_child().await
    }

    /// Takes the stderr pipe of the attached child, even after disconnection.
    /// Returns `None` unless the command set stderr to
    /// [`Stdio::piped`](std::process::Stdio::piped), and after the first call.
    ///
    /// Until you take the pipe, calls, notifications, replies and receives fail
    /// with [`ConnectionError::StderrNotTaken`](crate::ConnectionError::StderrNotTaken).
    /// [`Self::wait_child`] still works. [`Self::shutdown`] drains the pipe. Once you take it, read
    /// it until it ends. A full pipe blocks the child, and its writes fail once you drop the pipe.
    #[cfg(all(
        feature = "ipc",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.session.take_stderr()
    }

    /// Sends a WebSocket close frame with a status code and waits for the peer's close frame.
    ///
    /// Requires the `websocket` feature. Calls waiting for a reply end
    /// as with [`Self::shutdown`]. The driver finishes the message it is writing
    /// and discards queued writes, waking their senders before the handshake.
    /// It cuts the reason at the last UTF-8 character boundary that fits in 123 bytes.
    ///
    /// Set a deadline. The native driver stops reading while it writes the close
    /// frame, so the peer must keep reading even while sending. Dropping this future
    /// requests shutdown, which can interrupt the write or the handshake. The peer
    /// may already have received the frame.
    ///
    /// # Errors
    ///
    /// Returns [`ConnectionError::Unsupported`] for other transports and
    /// `ConnectionError::WebSocket(WebSocketError::InvalidCloseCode(code))`
    /// for a code the transport disallows. Native WebSockets accept the codes
    /// allowed by tungstenite. Browsers accept only 1000 and 3000 through 4999.
    /// Rejection also consumes the connection and requests shutdown.
    /// If the driver has already read the peer's close frame, it finishes the reply and
    /// returns [`ConnectionError::Closed`]. If the peer sent it first but the driver has yet to
    /// read it, this call can return `Ok(())`. Other connection or handshake failures return the
    /// transport error.
    #[cfg(feature = "websocket")]
    pub async fn close_with(self, code: u16, reason: &str) -> Result<(), ConnectionError> {
        self.session.close_with(code, reason).await
    }

    /// Stops I/O and waits for a spawned child to exit. Outstanding writes can
    /// be interrupted. A native WebSocket disconnects without a close handshake.
    ///
    /// In a browser, this waits for the driver to detach the event handlers and call `close()`.
    /// It does not wait for the peer's close frame.
    ///
    /// Returns the direct child's exit status even if it exited before this call,
    /// and `None` for other connections. A running child gets its configured exit timeout.
    /// Cancelling this future leaves that wait running in the background but
    /// loses the status. To keep it, pin the future and set the deadline on a
    /// `&mut` reference to it.
    ///
    /// # Errors
    ///
    /// Returns a task failure or an error reaping the child. A status that
    /// reports failure is not an error.
    pub async fn shutdown(self) -> io::Result<Option<ExitStatus>> {
        self.session.shutdown().await
    }

    fn require_extensions(&self) -> Result<(), ConnectionError> {
        // Negotiation is refused as well, so report the untaken pipe first.
        self.session.check_stderr_taken()?;
        if !self.session.negotiated() {
            return Err(ConnectionError::Unsupported);
        }

        Ok(())
    }

    fn check_method(&self, method: &str) -> Result<(), ConnectionError> {
        if matches!(method, extension::SUBSCRIBE | extension::UNSUBSCRIBE) {
            return Err(ConnectionError::Unsupported);
        }

        if method.starts_with("kelson/") && !self.session.negotiated() {
            return Err(ConnectionError::Unsupported);
        }

        Ok(())
    }
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection")
            .field("negotiated", &self.session.negotiated())
            .finish_non_exhaustive()
    }
}

// Converting here keeps `Session` out of the public API of `Connection`.
impl Session {
    pub fn into_connection(self) -> Connection {
        Connection { session: self }
    }
}

// Serializes the params of a call. A value that serializes to `null` sends none.
fn call_params(params: impl Serialize) -> Result<Option<RawJson>, ConnectionError> {
    let params = RawJson::new(&params)?;

    Ok((params.get() != "null").then_some(params))
}
