use std::num::NonZeroUsize;
#[cfg(all(
    feature = "io",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
use std::sync::Arc;

use tokio::sync::Semaphore;

// Only the builder documentation names `Connection`.
#[cfg(doc)]
use crate::Connection;
use crate::connection::Limits;
#[cfg(all(
    feature = "io",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
use crate::{Line, MessageLimit, connection::inspect::LineInspector};

/// Builder for a new [`Connection`]. Start with [`Connection::builder`] and finish
/// with the constructor for the transport.
#[cfg_attr(
    all(
        feature = "io",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ),
    doc = r#"
```
use kelson_jsonrpc::{Connection, MessageLimit};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> std::io::Result<()> {
let (local, remote) = tokio::io::duplex(1024);
let (reader, writer) = tokio::io::split(local);
let limit = MessageLimit::new(16 * 1024 * 1024).unwrap();
let client = Connection::builder().max_message_size(limit).build_from_io(reader, writer)?;
# drop((client, remote));
# Ok(())
# }
```
"#
)]
#[derive(Clone, Debug, Default)]
pub struct ConnectionBuilder {
    settings: Settings,
}

impl ConnectionBuilder {
    /// Limits NDJSON messages in both directions, [`crate::MAX_MESSAGE_SIZE`]
    /// by default. Give the peer the same limit. A message over the limit
    /// passed to [`Connection::call`], [`Connection::call_stream`], [`Connection::notify`] or
    /// [`Connection::respond`] fails with
    /// [`ConnectionError::Invalid`](crate::ConnectionError::Invalid) before it is queued, and
    /// the connection stays usable. Once [`Connection::resume`] starts setup, any
    /// failure closes the connection, including an oversized initialization
    /// request.
    ///
    /// A received message over the limit ends the connection with
    /// [`ConnectionError::MessageTooLarge`](crate::ConnectionError::MessageTooLarge).
    #[cfg(all(
        feature = "io",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    #[must_use]
    pub fn max_message_size(mut self, limit: MessageLimit) -> Self {
        self.settings.limits.message = limit;

        self
    }

    /// Accepts messages from the peer without the `jsonrpc` member as well. It is off by default.
    ///
    /// JSON-RPC 2.0 requires the member, so turn this on only for a peer that leaves it out. A
    /// member other than `"2.0"`, `null` included, still ends the connection, as other invalid
    /// messages do. Outgoing messages still carry the member.
    /// This setting applies to NDJSON and WebSocket connections alike.
    #[must_use]
    pub fn allow_missing_jsonrpc(mut self) -> Self {
        self.settings.allow_missing_jsonrpc = true;

        self
    }

    /// Calls `inspect` for both directions of an NDJSON connection made with
    /// `build_from_child` or `build_from_io`. Clones of the builder share the callback.
    /// Native WebSockets ignore this setting. Browser builds omit this method.
    ///
    /// [`Line::Received`] includes empty and malformed lines before decoding, with any CR
    /// intact. [`Line::Sent`] includes automatic refusals and cancellations just before
    /// writing, even if the write or flush later fails. Both omit LF, lines over the
    /// message limit, any unterminated input at EOF and what a child writes after the
    /// connection has ended.
    ///
    /// For a call stream, [`CallStream::id`](crate::CallStream::id) gives the request ID
    /// directly. To inspect an ID in a raw line, strip a trailing CR and call
    /// [`MessageLimit::decode`] with the limit of the connection, or
    /// [`MessageLimit::decode_lenient`] with [`Self::allow_missing_jsonrpc`]. Redact
    /// secrets before logging.
    ///
    /// The callback runs in the connection task, so hand slow work off to another task. A
    /// panic ends the connection and kills a spawned child at once, without its exit
    /// timeout. [`Connection::shutdown`] then reports the task failure and can return before
    /// the child is gone.
    #[cfg(all(
        feature = "io",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    #[must_use]
    pub fn inspect_lines(mut self, inspect: impl Fn(Line<'_>) + Send + Sync + 'static) -> Self {
        self.settings.inspect_lines = LineInspector(Some(Arc::new(inspect)));

        self
    }

    /// Pauses NDJSON reads when a peer request, notification, subscription event or call
    /// stream item finds no room in its queue by count or memory. The reader holds that
    /// one extra item while writes continue.
    ///
    /// This is off by default. It applies to `build_from_child` and `build_from_io`.
    /// Native WebSockets ignore it so pings and keep-alives continue.
    /// Browser builds omit this method.
    ///
    /// Keep draining all inbound queues during calls. A pause holds up later replies even
    /// before you start receiving. Waiting only for [`Connection::call`] can deadlock.
    ///
    /// If the peer sends only notifications before it replies, you can run the call and
    /// [`Connection::recv`] in one task. Pin the call outside the loop to avoid sending
    /// a new request after each notification. If receiving fails, still await the call,
    /// because its reply may have arrived before the connection ended.
    ///
    /// ```no_run
    /// use kelson_jsonrpc::{Connection, ConnectionError, Incoming, tokio};
    ///
    /// async fn probe(client: &Connection, mut handle: impl FnMut(Incoming)) -> Result<bool, ConnectionError> {
    ///     let mut call = std::pin::pin!(client.call::<bool>("probe", ()));
    ///     loop {
    ///         tokio::select! {
    ///             result = &mut call => break result,
    ///             message = client.recv() => match message {
    ///                 Ok(message) => handle(message),
    ///                 Err(_) => break call.await,
    ///             },
    ///         }
    ///     }
    /// }
    /// ```
    ///
    /// If the peer can keep writing without reading your replies, both sides can block on
    /// writes. Run [`Connection::respond`], [`Connection::notify`] and
    /// [`Subscription::ack`](crate::Subscription::ack) concurrently with `recv` for such a
    /// peer, and do not use [`Connection::serve`], which sends each reply before it receives again.
    ///
    /// Set deadlines for [`Connection::initialize`], [`Connection::resume`] and
    /// [`Connection::subscribe`]. You cannot call `recv` while `initialize` borrows the connection,
    /// or read events until `resume` or `subscribe` returns the subscription. If the peer sends
    /// more than the queue can hold before replying, the connection cannot reach the reply.
    ///
    /// A pause does not delay reaping a child. Keep receiving to read its remaining output
    /// and reach EOF. If a write fails, the connection discards unread output. It processes
    /// lines already buffered only up to the first item that needs room. You receive the
    /// queued items in order, then the write error.
    #[cfg(all(
        feature = "io",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    #[must_use]
    pub fn wait_when_full(mut self) -> Self {
        self.settings.limits.wait_when_full = true;

        self
    }

    /// Sets how many calls can wait for a reply at once, 256 by default. Once
    /// there is room to send it, a further call fails with
    /// [`ConnectionError::Busy`](crate::ConnectionError::Busy). The requests behind
    /// [`Connection::subscribe`] and [`Subscription`](crate::Subscription) count
    /// too. Each waiting call gets one reply of at most the
    /// message limit, 1 GiB of JSON in all with both
    /// defaults.
    #[must_use]
    pub fn max_concurrent_requests(mut self, max: NonZeroUsize) -> Self {
        self.settings.limits.max_concurrent_requests = max.get();

        self
    }

    /// Sets how many messages each inbound queue holds, 1024 by default. One
    /// queue takes peer requests and notifications, one the events of a
    /// subscription, and each [`Connection::call_stream`] has its own for what
    /// arrives before its reply. [`Connection`] describes the default overflow behavior.
    /// On NDJSON connections, `Self::wait_when_full` pauses reads until there is room.
    ///
    /// The queues are also bounded by memory, which this method does not
    /// change. Requests, notifications and events share 64 MiB, and all call
    /// streams share another 64 MiB. A request, a notification or a progress
    /// item counts as its JSON text. The connection estimates what a parsed event
    /// takes, which for many small objects is about a hundred times the length
    /// of their JSON. An empty queue takes one message whatever its size, so
    /// each 64 MiB can be exceeded by one message for every queue that draws on
    /// it. A capacity above what Tokio channels support is reduced to that.
    #[must_use]
    pub fn receive_buffer_capacity(mut self, capacity: NonZeroUsize) -> Self {
        self.settings.limits.receive_buffer_capacity = capacity.get().min(Semaphore::MAX_PERMITS);

        self
    }
}

// Settings that the transport constructors take from a builder.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub limits: Limits,
    pub allow_missing_jsonrpc: bool,
    #[cfg(all(
        feature = "io",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    pub inspect_lines: LineInspector,
}

impl From<ConnectionBuilder> for Settings {
    fn from(builder: ConnectionBuilder) -> Self {
        builder.settings
    }
}
