//! Handles peer requests and notifications and reports replies that cannot be sent.

use serde::Serialize;

use super::Connection;
use crate::{ConnectionError, Id, Incoming, JsonRpcError, ProtocolError};

impl Connection {
    /// Runs an asynchronous handler for peer requests and notifications.
    /// The handler receives each [`Incoming::Request`] or [`Incoming::Notification`], which
    /// [`Incoming::parse`] reads as your enum, and returns the result of a request. Notification
    /// results are discarded. Run this alongside outgoing calls, or use [`Self::recv`]
    /// and [`Self::respond`] directly for concurrent handlers.
    /// Cancelling this future may abandon a request already in the handler.
    ///
    /// ```no_run
    /// use kelson_jsonrpc::{Connection, ConnectionError, ProtocolError};
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize)]
    /// #[serde(tag = "method", content = "params", rename_all = "snake_case")]
    /// enum Ask {
    ///     Confirm { path: String },
    /// }
    ///
    /// # async fn run(client: Connection) -> Result<(), ConnectionError> {
    /// client
    ///     .serve(|message| async move {
    ///         match message.parse::<Ask>() {
    ///             Ok(Some(Ask::Confirm { path })) => Ok(path.ends_with(".log")),
    ///             Ok(None) => Err(ProtocolError::MethodNotFound.into()),
    ///             Err(_) => Err(ProtocolError::InvalidParams.into()),
    ///         }
    ///     })
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// By default, notifications that found no room before the first call of this method,
    /// [`Self::recv`] or [`Self::try_recv`] are lost without a sign. After that the loop has to
    /// keep up with them, as [`Self::recv`] describes. It also says when messages go to
    /// a [call stream](Self::call_stream) instead of this loop.
    ///
    /// # Errors
    ///
    /// Stops the loop and returns the error if receiving a message or sending a reply fails.
    /// A reply that fails validation, for example because it exceeds the message limit, does
    /// not stop the loop. The peer gets JSON-RPC error -32603, `Internal error`, in its
    /// place. If that fails validation too, because the request ID nearly fills the limit,
    /// the request stays unanswered.
    pub async fn serve<F, Fut, R>(&self, mut handler: F) -> Result<(), ConnectionError>
    where
        F: FnMut(Incoming) -> Fut,
        Fut: Future<Output = Result<R, JsonRpcError>>,
        R: Serialize,
    {
        loop {
            let message = self.recv().await?;
            match &message {
                Incoming::Request { id, .. } => {
                    let id = id.clone();
                    let reply = handler(message).await;
                    self.respond_or_report(id, reply).await?;
                },
                Incoming::Notification { .. } => {
                    let _ = handler(message).await;
                },
            }
        }
    }

    // Replies for `serve`. The loop answers every peer, so one reply that cannot be sent must not
    // stop it. The log names only the failure, since the request and the reply can hold secrets.
    async fn respond_or_report<R: Serialize>(
        &self,
        id: Id,
        reply: Result<R, JsonRpcError>,
    ) -> Result<(), ConnectionError> {
        match self.respond(id.clone(), reply).await {
            Err(ConnectionError::Invalid(error)) => {
                tracing::warn!(
                    target: "kelson_jsonrpc::connection",
                    %error,
                    "replaced a reply that cannot be sent with an internal error"
                );
            },
            sent => return sent,
        }

        let error = ProtocolError::InternalError.into();

        match self.respond(id, Err::<(), _>(error)).await {
            Err(ConnectionError::Invalid(error)) => {
                tracing::warn!(
                    target: "kelson_jsonrpc::connection",
                    %error,
                    "left a peer request unanswered: no reply to it can be sent"
                );

                Ok(())
            },
            sent => sent,
        }
    }
}
