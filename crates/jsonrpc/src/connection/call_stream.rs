use std::fmt;

use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

#[cfg(doc)]
use crate::Connection;
use crate::{
    ConnectionError, Id, Incoming, RawJson, TryRecvError,
    connection::{Queued, ReplyMode, SentRequest, Session},
};

/// Call that gives what the peer sends before its reply. [`Connection::call_stream`] makes one.
///
/// Read it with [`Self::recv`] or [`Self::try_recv`] until either returns `Ok(None)`, then take the
/// reply with [`Self::reply`].
///
/// Messages that you have not read wait in a queue of 1024, a number that
/// [`ConnectionBuilder::receive_buffer_capacity`](crate::ConnectionBuilder::receive_buffer_capacity)
/// changes, and all call streams on one connection share 64 MiB of memory.
/// `ConnectionBuilder::wait_when_full` pauses NDJSON reads
/// until there is room, including reads of replies to other calls.
///
/// By default, a peer request that finds no room is refused, as [`Connection`] describes.
/// A notification that finds no room fails the call with
/// [`ConnectionError::StreamOverflow`] and leaves the connection open. A peer without the
/// extensions keeps running that call, and its late reply is ignored. Its next requests and
/// notifications go to [`Connection::recv`], so receive and answer them there, or it may wait for
/// you forever. A stream that you open meanwhile gets them instead, mixed with those of its own
/// call.
///
/// Dropping the stream before the reply gives the call up. The connection asks a peer with the
/// extensions to cancel it, if queue space permits. JSON-RPC itself has no cancellation, so other
/// peers keep running the request. Use [`Self::id`] to send the cancellation notification
/// that the peer understands, then read the stream to the end.
///
/// A drop also discards what you have not read. The connection answers the unread requests with
/// JSON-RPC error code 1, the gRPC number of `CANCELLED`. If this reply or a refusal for a full
/// queue exceeds the message limit with the original ID, the request goes unanswered and the
/// connection stays open.
/// What arrives from then on is handled as after an overflow: a late reply is ignored, and the
/// requests and notifications go to [`Connection::recv`] or the next stream.
/// A request or notification still waiting for room in a plain stream goes to [`Connection::recv`].
#[must_use = "dropping a call stream gives the call up"]
pub struct CallStream {
    request: SentRequest,
    messages: mpsc::Receiver<Queued<Incoming>>,
    // How the call ended, once the reader has reached the end of the stream.
    outcome: Option<Result<RawJson, ConnectionError>>,
}

pub async fn open(
    connection: &Session,
    method: &str,
    params: Option<RawJson>,
) -> Result<CallStream, ConnectionError> {
    let (sender, messages) = connection.stream_channel();
    let request = connection
        .send_request(method, params, ReplyMode::Stream(sender))
        .await?;

    Ok(CallStream {
        request,
        messages,
        outcome: None,
    })
}

impl CallStream {
    /// Returns the ID sent with this request.
    ///
    /// ```
    /// # use kelson_jsonrpc::{CallStream, Connection, ConnectionError, serde_json::json};
    /// # async fn cancel(client: &Connection, stream: &CallStream) -> Result<(), ConnectionError> {
    /// client.notify(&json!({
    ///     "method": "$/cancelRequest",
    ///     "params": { "id": stream.id() }
    /// })).await?;
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn id(&self) -> &Id {
        &self.request.id
    }

    /// Receives the next message that arrived before the reply, in the order of arrival, and
    /// `None` once the peer has replied. Read a message with [`Incoming::parse`]. Only requests
    /// need a [reply](Connection::respond). Cancellation leaves the message for the next call.
    ///
    /// # Errors
    ///
    /// Once the messages that had arrived are read, returns the error that broke the stream:
    /// [`ConnectionError::StreamOverflow`] or the terminal connection error. A peer that refuses
    /// the call has replied, so this method returns `None` and [`Self::reply`] returns the error.
    pub async fn recv(&mut self) -> Result<Option<Incoming>, ConnectionError> {
        if let Some(message) = self.messages.recv().await {
            return Ok(Some(message.into_item()));
        }

        self.finish()
    }

    /// Takes the next message without waiting, in the same order as [`Self::recv`].
    /// Returns `Ok(None)` once the peer has replied, even if it refused the call.
    /// Read the reply with [`Self::reply`].
    ///
    /// # Errors
    ///
    /// Returns [`TryRecvError::Empty`] while neither a message nor the reply is available.
    /// If the stream fails, returns [`TryRecvError::Connection`] after the queued messages.
    pub fn try_recv(&mut self) -> Result<Option<Incoming>, TryRecvError> {
        match self.messages.try_recv() {
            Ok(message) => Ok(Some(message.into_item())),
            Err(mpsc::error::TryRecvError::Empty) => Err(TryRecvError::Empty),
            Err(mpsc::error::TryRecvError::Disconnected) => self.finish().map_err(Into::into),
        }
    }

    /// Parses the reply as `T` once [`Self::recv`] or [`Self::try_recv`] has returned `Ok(None)`.
    /// `T` is any type that [`Connection::call`] takes as a result.
    ///
    /// # Errors
    ///
    /// Returns [`ConnectionError::Remote`] if the peer refused the call, and
    /// [`ConnectionError::Protocol`] if the result does not match `T`. Before you reach the end,
    /// returns [`ConnectionError::StreamNotEnded`]. If the stream failed, returns the same error.
    pub fn reply<T: DeserializeOwned>(&self) -> Result<T, ConnectionError> {
        match &self.outcome {
            // The error leaves out the message of `serde`, which can quote the result.
            Some(Ok(result)) => result.parse().map_err(|_| ConnectionError::Protocol),
            Some(Err(error)) => Err(error.clone()),
            None => Err(ConnectionError::StreamNotEnded),
        }
    }

    fn finish(&mut self) -> Result<Option<Incoming>, ConnectionError> {
        // The queue closes only once the call has ended.
        let outcome = self.outcome.get_or_insert_with(|| self.request.outcome());

        match outcome {
            Ok(_) | Err(ConnectionError::Remote(_)) => Ok(None),
            Err(error) => Err(error.clone()),
        }
    }
}

impl Drop for CallStream {
    fn drop(&mut self) {
        if self.outcome.is_none() {
            self.request.discard(&mut self.messages);
        }
    }
}

impl fmt::Debug for CallStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallStream").finish_non_exhaustive()
    }
}
