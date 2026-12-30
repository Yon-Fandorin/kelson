use std::{any::TypeId, fmt, sync::Arc, time::SystemTime};

use serde_json::error::Category;

use crate::{
    Error, Kind, Message, MessageKind, Meta, Queue, Result, discard::discard, store::Entry,
};

/// Maximum encoded JSON body size in bytes, as in `assert_eq!(MAX_PAYLOAD, 1 << 20)`.
pub const MAX_PAYLOAD: usize = 1024 * 1024;

/// An encoded message whose clones share the immutable JSON body.
/// Read a staged body with `entry.decode::<BuildReport>()?`.
#[derive(Clone)]
#[non_exhaustive]
pub struct Envelope {
    /// Message headers.
    pub meta: Meta,

    /// How the sender submitted the message.
    pub kind: MessageKind,

    message_type: Option<TypeId>,
    queue: Option<Queue>,
    visible_at: Option<SystemTime>,
    expires_at: Option<SystemTime>,
    body: Arc<[u8]>,
}

impl Entry {
    pub fn to_envelope(&self) -> Envelope {
        Envelope {
            meta: self.meta.clone(),
            kind: self.kind,
            message_type: self.message_type,
            queue: self.queue,
            visible_at: self.visible_at.map(|at| at.wall),
            expires_at: self.expires_at,
            body: self.body.clone(),
        }
    }

    pub fn decode<M: Message>(&self) -> Result<M> {
        decode_as(self.message_type, &self.body)
    }
}

impl Envelope {
    /// Returns the scheduled wall time, as in `entry.visible_at() == Some(midnight)`.
    pub fn visible_at(&self) -> Option<SystemTime> {
        self.visible_at
    }

    /// Returns the queue that assigned the sequence number, as in `entry.queue() ==
    /// Some(Queue::Journal)`. A staged message has no queue yet.
    pub fn queue(&self) -> Option<Queue> {
        self.queue
    }

    /// Returns the exclusive deadline across all attempts, as in `entry.expires_at() == Some(end)`.
    pub fn expires_at(&self) -> Option<SystemTime> {
        self.expires_at
    }

    /// Checks the original Rust type, including parameters, as in `entry.is::<Report<u32>>()`.
    pub fn is<M: Message>(&self) -> bool {
        self.message_type == Some(TypeId::of::<M>())
    }

    /// Reads the original JSON body with `entry.decode::<BuildReport>()?`.
    ///
    /// # Errors
    ///
    /// Returns `InvalidArgument` for a type mismatch or incompatible JSON.
    pub fn decode<M: Message>(&self) -> Result<M> {
        decode_as(self.message_type, &self.body)
    }
}

fn decode_as<M: Message>(message_type: Option<TypeId>, body: &[u8]) -> Result<M> {
    if message_type != Some(TypeId::of::<M>()) {
        return Err(Error::from_kind(Kind::InvalidArgument).context("message type mismatch"));
    }

    decode(body)
}

pub fn decode<M: Message>(body: &[u8]) -> Result<M> {
    let mut decoder = serde_json::Deserializer::from_slice(body);
    let message = M::deserialize(&mut decoder).map_err(decode_error)?;
    if let Err(error) = decoder.end() {
        discard(message);

        return Err(decode_error(error));
    }

    Ok(message)
}

impl fmt::Debug for Envelope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Envelope")
            .field("meta", &self.meta)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

// Serde can quote the rejected value, so report only the category and location.
fn decode_error(error: serde_json::Error) -> Error {
    let category = match error.classify() {
        Category::Io => "read",
        Category::Syntax => "syntax",
        Category::Data => "data",
        Category::Eof => "end of input",
    };

    Error::from_kind(Kind::InvalidArgument).context(format!(
        "message body did not decode: {category} error at line {} column {}",
        error.line(),
        error.column()
    ))
}

#[cfg(test)]
mod tests;
