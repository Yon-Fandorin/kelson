//! Selects the destination of each inbound message and completes pending calls.

use std::sync::MutexGuard;

use serde::{Deserialize, de::IgnoredAny};
use serde_json::Value;
use tokio::sync::mpsc;

use super::{
    delivery::deliver,
    shared::{ReplyMode, Routes, Shared},
};
use crate::{
    ConnectionError, Id, Incoming, JsonRpcError, Message, RawJson, RemoteError,
    connection::{
        budget::Queued,
        size::{incoming_bytes, value_bytes},
    },
    extension,
};

// The members of the params of a progress notification that routing reads. The notification
// itself goes to the call stream as it arrived.
#[derive(Deserialize)]
struct ProgressTarget {
    id: String,
    // Required, though nothing here reads it.
    #[serde(rename = "item")]
    _item: IgnoredAny,
}

impl Shared {
    // Returns the message that the connection owes the peer for this one, if any.
    //
    // Sending or dropping a sender can synchronously wake a caller that
    // inspects this connection. Release the routes lock before either.
    pub async fn route(
        &self,
        message: Message,
        incoming: &mpsc::Sender<Queued<Incoming>>,
    ) -> Result<Option<Message>, ConnectionError> {
        // Keep only what delivery needs after releasing the routes lock.
        enum Target {
            Event(mpsc::Sender<Queued<Value>>, Option<RawJson>),
            Progress(String, Option<RawJson>),
            Peer {
                message: Incoming,
                stream: Option<(Id, mpsc::Sender<Queued<Incoming>>)>,
                receiving: bool,
            },
        }

        let target = {
            let mut routes = self.routes();
            // A WebSocket can still be finishing its current write after close_with
            // has ended the calls. Keep reading so that the peer can make progress.
            if routes.closed.is_some() {
                return Ok(None);
            }

            let stream_ready = routes.before_plain_stream == Some(0);
            if let Some(left @ 1..) = &mut routes.before_plain_stream {
                *left -= 1;
            }

            let peer = |message| Target::Peer {
                message,
                stream: routes
                    .plain_stream()
                    .filter(|_| stream_ready)
                    .map(|(call, stream)| (call.clone(), stream.clone())),
                receiving: routes.receiving,
            };

            match message {
                Message::Success { id, result } => return reply(self, routes, id, Ok(result)),
                Message::Failure { id, error } => return reply(self, routes, id, Err(error)),
                Message::Notification { method, params }
                    if method == extension::EVENT && routes.negotiated =>
                {
                    let Some(events) = routes.events.clone() else {
                        return Ok(None);
                    };

                    Target::Event(events, params)
                },
                Message::Notification { method, params }
                    if method == extension::PROGRESS && routes.negotiated =>
                {
                    Target::Progress(method, params)
                },
                Message::Request { id, method, params } => {
                    peer(Incoming::Request { id, method, params })
                },
                Message::Notification { method, params } => {
                    peer(Incoming::Notification { method, params })
                },
            }
        };

        match target {
            Target::Event(events, params) => {
                let event = parsed_params(params)?;
                if !event.is_object() {
                    return Err(ConnectionError::Protocol);
                }

                let bytes = value_bytes(&event);
                deliver(&self.budget, &events, event, bytes).await?;
            },
            Target::Progress(method, params) => {
                let id = progress_target(params.as_ref())?;
                let stream = self.routes().stream_queue(&id).cloned();
                if let Some(stream) = stream {
                    let message = Incoming::Notification { method, params };
                    let bytes = incoming_bytes(&message);
                    if deliver(&self.stream_budget, &stream, message, bytes)
                        .await
                        .is_err()
                    {
                        return Ok(self.fail_call(&id, ConnectionError::StreamOverflow));
                    }
                }
            },
            Target::Peer {
                message,
                stream,
                receiving,
            } => {
                return self.enqueue(incoming, message, stream, receiving).await;
            },
        }

        Ok(None)
    }
}

fn reply(
    shared: &Shared,
    mut routes: MutexGuard<'_, Routes>,
    id: Id,
    result: Result<RawJson, JsonRpcError>,
) -> Result<Option<Message>, ConnectionError> {
    let Some(call) = routes.pending.remove(&id) else {
        drop(routes);
        tracing::debug!("ignored a reply with no matching call");

        return Ok(None);
    };

    if let (Ok(result), ReplyMode::Resume(expected)) = (&result, &call.mode) {
        // Activate the route before reading the frame after initialize. A result
        // that does not parse reads as `null`, which the checks refuse.
        let reply = result.parse::<Value>().unwrap_or_default();
        let confirmed = reply.get("session_id").and_then(Value::as_str) == Some(expected.as_str())
            && reply.get("subscribed").and_then(Value::as_bool) == Some(true);
        let refused = if !extension::supports_kelson(&reply) {
            Some(ConnectionError::Unsupported)
        } else if !confirmed {
            Some(ConnectionError::Protocol)
        } else {
            None
        };

        if let Some(error) = refused {
            drop(routes);
            // The caller can drop its subscription as soon as the reply wakes it.
            shared.close(error.clone());
            let _ = call.reply.send(Err(error.clone()));

            return Err(error);
        }

        routes.negotiated = true;
    }

    let negotiated = routes.negotiated;
    drop(routes);

    let result = result.map_err(|error| {
        if negotiated {
            RemoteError::kelson(error).into()
        } else {
            RemoteError::external(error).into()
        }
    });

    let _ = call.reply.send(result);

    Ok(None)
}

// Parses the params of an event, which waits in its queue as a value.
fn parsed_params(params: Option<RawJson>) -> Result<Value, ConnectionError> {
    params
        .and_then(|params| params.parse().ok())
        .ok_or(ConnectionError::Protocol)
}

// Returns the ID of the call that a progress notification belongs to.
fn progress_target(params: Option<&RawJson>) -> Result<Id, ConnectionError> {
    params
        // `serde` also reads a struct from an array, which is not a progress notification.
        .filter(|params| params.get().starts_with('{'))
        .and_then(|params| params.parse::<ProgressTarget>().ok())
        .map(|target| Id::String(target.id))
        .ok_or(ConnectionError::Protocol)
}

#[cfg(test)]
mod tests;
