use std::fmt;

use serde_json::{Value, json};
use tokio::sync::mpsc;

#[cfg(doc)]
use crate::Connection;
use crate::{
    ConnectionError, Message, RawJson,
    connection::{Link, Queued, ReplyMode, Session},
    extension,
};

pub async fn resume(
    connection: &Session,
    session_id: &str,
    mut params: Value,
) -> Result<Subscription, ConnectionError> {
    if connection.negotiated() {
        return Err(ConnectionError::AlreadyNegotiated);
    }

    if !extension::supports_kelson(&params) {
        return Err(ConnectionError::Unsupported);
    }

    if session_id.trim().is_empty() {
        return Err(ConnectionError::Protocol);
    }

    params["session_id"] = Value::String(session_id.to_owned());
    let subscription = Subscription::attach(connection, true)?;
    connection
        .request(
            extension::INITIALIZE,
            Some(RawJson::new(&params)?),
            ReplyMode::Resume(session_id.to_owned()),
        )
        .await?;

    Ok(subscription)
}

pub async fn subscribe(
    connection: &Session,
    topics: &[&str],
    from_seq: Option<u64>,
) -> Result<Subscription, ConnectionError> {
    if topics.is_empty() || topics.iter().any(|topic| topic.is_empty()) {
        return Err(ConnectionError::Protocol);
    }

    let params = RawJson::new(&extension::subscription(topics, from_seq))?;
    // Install the receiver first. The first event may share a read
    // with the response, or even arrive just before it.
    let mut subscription = Subscription::attach(connection, false)?;
    match connection
        .request(extension::SUBSCRIBE, Some(params), ReplyMode::Call)
        .await
    {
        Ok(reply) => {
            subscription.from_seq = reply
                .parse::<Value>()
                .ok()
                .and_then(|reply| reply.get("from_seq").and_then(Value::as_u64));

            Ok(subscription)
        },
        Err(error) => {
            subscription.release();

            Err(error)
        },
    }
}

/// Live subscription to one or more topics on a connection.
///
/// It does not borrow its [`Connection`], so you can move it to another task. Once
/// you drop the connection or call [`Connection::shutdown`] or `Connection::close_with`,
/// [`Self::recv`] returns the events that had arrived and then the error that
/// ended the connection. That is [`ConnectionError::Closed`] unless the connection
/// had already failed. Keep the connection for as long as you read.
///
/// Call [`Self::unsubscribe`] before dropping it to reuse the connection.
/// Dropping a live subscription closes the connection, so the other calls on it
/// fail too. The drop does not unsubscribe, because that would end the session's
/// subscription and [`Connection::resume`] could not continue where it stopped.
/// If your calls must go on after a subscription ends, open it on a separate
/// [`Connection`].
///
/// If another connection [resumes](Connection::resume) the session, the server
/// may stop sending events here while leaving the connection open. In that
/// case [`Self::recv`] keeps waiting. Use [`Self::ping`] to check the session.
#[must_use = "dropping a live subscription closes the connection"]
pub struct Subscription {
    link: Link,
    events: mpsc::Receiver<Queued<Value>>,
    from_seq: Option<u64>,
    active: bool,
}

impl Subscription {
    /// Returns the sequence that delivery started after, as the server reported it
    /// to [`Connection::subscribe`]. If the session is gone before the first
    /// acknowledgement, pass it to `subscribe` to start from the same place.
    ///
    /// Returns `None` after [`Connection::resume`] and for a server that reports no
    /// position.
    #[must_use]
    pub fn from_seq(&self) -> Option<u64> {
        self.from_seq
    }

    /// Receives the next CloudEvent object. Cancellation preserves it.
    ///
    /// The server may wait for an [acknowledgement](Self::ack) before sending
    /// the next event. After processing an event, acknowledge it with the number
    /// in its `sequence` string.
    ///
    /// ```no_run
    /// use kelson_jsonrpc::Subscription;
    ///
    /// # async fn run(mut orders: Subscription) -> Result<(), Box<dyn std::error::Error>> {
    /// loop {
    ///     let event = orders.recv().await?;
    ///     println!("{event}"); // Process the event here.
    ///     let seq = event["sequence"].as_str().ok_or("missing sequence")?.parse()?;
    ///     orders.ack(seq).await?;
    /// }
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the terminal connection error once the event queue is empty.
    pub async fn recv(&mut self) -> Result<Value, ConnectionError> {
        self.events
            .recv()
            .await
            .map(Queued::into_item)
            .ok_or_else(|| self.link.failure())
    }

    /// Refreshes the session on an idle connection.
    ///
    /// # Errors
    ///
    /// Returns the call error if the peer cannot confirm the ping, for example
    /// if another connection has taken over the session.
    pub async fn ping(&self) -> Result<(), ConnectionError> {
        self.link
            .request(extension::PING, None, ReplyMode::Call)
            .await?;

        Ok(())
    }

    /// Acknowledges an event after application processing. `seq` is the number
    /// in the event's `sequence` string, as the loop at [`Self::recv`] shows.
    /// This completes like [`Connection::notify`]. Success does not guarantee that the peer
    /// persisted the acknowledgement.
    ///
    /// If you cancel after the acknowledgement is queued, the server may
    /// still record it and reject a retry of the same sequence number.
    /// Call [`Connection::resume`] on a fresh connection with the original
    /// session ID to resume from the position the server saved.
    ///
    /// # Errors
    ///
    /// Returns the send error if the acknowledgement cannot be sent.
    pub async fn ack(&self, seq: u64) -> Result<(), ConnectionError> {
        let params = RawJson::new(&json!({"seq": seq}))?;

        self.link
            .send(Message::Notification {
                method: extension::ACK.into(),
                params: Some(params),
            })
            .await
    }

    /// Ends the subscription and discards unread events.
    ///
    /// # Errors
    ///
    /// Returns the error of the call, such as [`ConnectionError::Remote`] if the
    /// server refuses it. A failed or cancelled unsubscribe closes the
    /// connection.
    pub async fn unsubscribe(mut self) -> Result<(), ConnectionError> {
        // Ignore events already in transit but keep the slot until confirmation.
        self.events.close();

        self.link
            .request(extension::UNSUBSCRIBE, None, ReplyMode::Call)
            .await?;
        self.release();

        Ok(())
    }

    fn attach(connection: &Session, resuming: bool) -> Result<Self, ConnectionError> {
        let (link, events) = connection.subscribe(resuming)?;

        Ok(Self {
            link,
            events,
            from_seq: None,
            active: true,
        })
    }

    fn release(&mut self) {
        self.link.unsubscribe();
        self.active = false;
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if self.active {
            self.link.stop_if_open();
        }
    }
}

impl fmt::Debug for Subscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subscription").finish_non_exhaustive()
    }
}
