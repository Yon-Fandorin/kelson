//! Queue routes and the typed handlers behind them.

use std::{
    any::TypeId,
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

use futures_util::future::BoxFuture;
use tokio_util::sync::CancellationToken;

use super::{
    scope::{Output, Scope},
    state::Dispatch,
    stream::Stream,
};
#[cfg(feature = "postgres")]
use crate::Queue;
use crate::{
    DeliveryPolicy, Error, Handler, Kind, Message, MessageKind, Result, envelope, policy,
    store::{Entry, Registration, Slots},
};

type Invoke =
    dyn for<'a> Fn(Scope, &'a [u8]) -> BoxFuture<'a, Result<Option<Output>>> + Send + Sync;

pub struct Route {
    pub slots: Slots,
    pub policy: DeliveryPolicy,
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub durable: bool,
    pub forwarding: AtomicUsize,
    pub message_type: TypeId,
    invoke: Box<Invoke>,
}

impl Route {
    pub fn available(&self) -> usize {
        self.slots.available - self.forwarding.load(Ordering::Relaxed)
    }

    pub fn registration(&self) -> Registration {
        Registration {
            kind: self.slots.kind,
            group: self.slots.group.clone(),
            topic: self.slots.topic,
            version: self.slots.version,
            ordering: self.policy.ordering,
        }
    }

    pub fn invoke<'a>(
        &self,
        app: &Arc<Dispatch>,
        journal: bool,
        message: &'a Entry,
        cancel: CancellationToken,
        deadline: Option<Instant>,
    ) -> BoxFuture<'a, Result<Option<Output>>> {
        let scope = Scope {
            app: app.clone(),
            stream: Stream::Handler,
            permit: None,
            meta: message.meta.clone(),
            journal,
            cancel,
            deadline,
            expires_at: message.expires_at,
            output: Output {
                #[cfg(feature = "postgres")]
                journal_route: (message.queue == Some(Queue::Journal)).then_some(self.slots.route),
                ..Output::default()
            },
        };

        (self.invoke)(scope, &message.body)
    }
}

#[derive(Default)]
pub struct Routes(Vec<Route>);

impl Deref for Routes {
    type Target = [Route];

    fn deref(&self) -> &[Route] {
        &self.0
    }
}

impl Routes {
    pub fn register<M: Message>(
        &mut self,
        group: &str,
        handler: impl Handler<M>,
        policy: DeliveryPolicy,
    ) -> Result<()> {
        policy::validate(policy)?;
        if group.trim().is_empty()
            || M::TOPIC.trim().is_empty()
            || M::VERSION == 0
            || M::CONCURRENCY == 0
            || M::KIND == MessageKind::Request
        {
            return Err(Error::from_kind(Kind::InvalidArgument).context("invalid queue route"));
        }

        let message_type = TypeId::of::<M>();
        for route in &self.0 {
            let slot = &route.slots;
            if slot.topic == M::TOPIC
                && slot.version == M::VERSION
                && (route.message_type != message_type
                    || slot.group == group
                    || M::KIND == MessageKind::Command)
            {
                return Err(conflict::<M>(group));
            }
        }

        let handler = Arc::new(handler);
        self.0.push(Route {
            slots: Slots {
                route: self.0.len(),
                kind: M::KIND,
                group: group.to_owned(),
                topic: M::TOPIC,
                version: M::VERSION,
                available: M::CONCURRENCY,
            },
            policy,
            #[cfg(any(feature = "sqlite", feature = "postgres"))]
            durable: M::DURABLE,
            forwarding: AtomicUsize::new(0),
            message_type,
            invoke: Box::new(move |mut scope, body| {
                let handler = handler.clone();

                Box::pin(async move {
                    let msg = envelope::decode::<M>(body)?;
                    // A spawned task may first run after admission closed. Return its lease.
                    let Ok(permit) = scope.app.admit() else {
                        return Ok(None);
                    };

                    scope.permit = permit;
                    scope.check_limits()?;

                    let mut cx = scope.into_cx();
                    handler.handle(&mut cx, msg).await?;

                    Ok(Some(Scope::from(cx).output))
                })
            }),
        });

        Ok(())
    }
}

pub fn conflict<M: Message>(group: &str) -> Error {
    Error::from_kind(Kind::AlreadyExists).context(format!(
        "handler conflict in group {group} for {} version {}, check duplicate registrations and message types",
        M::TOPIC, M::VERSION
    ))
}
