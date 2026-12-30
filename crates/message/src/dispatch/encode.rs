//! Resolves a queued destination and stamps the body before it enters the outbox.

use std::{any::TypeId, time::UNIX_EPOCH};

use uuid::Builder;

use super::{SendOptions, options, route::Route, state::Dispatch};
#[cfg(feature = "postgres")]
use crate::journal::Backend;
use crate::{Error, Kind, MAX_PAYLOAD, Message, MessageKind, Meta, Result, store::Entry};

// UUID v7 stores the timestamp in 48 bits.
const MAX_UUID_MILLIS: u128 = (1 << 48) - 1;

impl Dispatch {
    fn destination<M: Message>(&self) -> Result<Option<&Route>> {
        let route = self
            .routes
            .iter()
            .find(|r| r.slots.topic == M::TOPIC && r.slots.version == M::VERSION);
        if route.is_some_and(|r| r.message_type != TypeId::of::<M>()) {
            return Err(Error::from_kind(Kind::InvalidArgument).context("message type mismatch"));
        }

        Ok(route)
    }

    pub fn encode<M: Message>(
        &self,
        message: M,
        parent: Option<&Meta>,
        options: SendOptions,
    ) -> Result<Entry> {
        let target = match M::KIND {
            MessageKind::Command => match self.destination::<M>()? {
                Some(route) => Some(route.slots.group.clone()),
                #[cfg(feature = "postgres")]
                None if M::DURABLE && matches!(self.journal, Some(Backend::Postgres(_))) => None,
                None => return Err(Error::from_kind(Kind::NotFound).context("no command handler")),
            },
            MessageKind::Event => {
                self.destination::<M>()?;

                None
            },
            MessageKind::Request => None,
        };

        let time = self.clock.wall_time();
        // Serialization time counts toward both the schedule and the deadline.
        let (visible_at, expires_at) = options::resolve(options, time, self.clock.as_ref())?;

        let parent = parent.filter(|m| !m.id.is_nil());
        let body = serde_json::to_vec(&message).map_err(|_| {
            Error::from_kind(Kind::InvalidArgument).context("message did not encode")
        })?;
        if body.len() > MAX_PAYLOAD {
            return Err(Error::from_kind(Kind::InvalidArgument).context("message body too large"));
        }

        let millis = time.duration_since(UNIX_EPOCH)?.as_millis();
        if millis > MAX_UUID_MILLIS {
            return Err(
                Error::from_kind(Kind::InvalidArgument).context("timestamp exceeds UUID v7 range")
            );
        }

        let mut bytes = [0; 10];
        getrandom::fill(&mut bytes).map_err(Error::msg)?;
        let id = Builder::from_unix_timestamp_millis(millis as u64, &bytes).into_uuid();

        Ok(Entry {
            meta: Meta {
                id,
                source: self.source.clone(),
                topic: M::TOPIC,
                version: M::VERSION,
                key: message.key(),
                seq: None,
                time,
                correlation_id: parent.map_or(id, |m| m.correlation_id),
                causation_id: parent.map(|m| m.id),
                attempt: 1,
            },
            kind: M::KIND,
            message_type: Some(TypeId::of::<M>()),
            queue: None,
            history: self.history.clone(),
            target,
            visible_at,
            expires_at,
            body: body.into(),
        })
    }
}
