//! Configuration ends when the application starts sharing the dispatcher.

use std::{any::TypeId, sync::Arc};

use super::{request::Call, route::conflict, state::Dispatch};
use crate::{
    DeliveryPolicy, Error, Event, Handler, History, Kind, Message, MessageKind, Result, history,
    lifecycle, policy,
};
#[cfg(any(feature = "sqlite", feature = "postgres"))]
use crate::{Journal, journal::Backend};

pub fn configure(app: &mut Arc<Dispatch>) -> Result<&mut Dispatch> {
    Arc::get_mut(app)
        .filter(|app| !app.is_started() && !app.memory.has_entries())
        .ok_or_else(|| {
            Error::from_kind(Kind::FailedPrecondition)
                .context("configure the dispatcher before sharing or using it")
        })
}

impl Dispatch {
    pub fn attach_lifecycle(&mut self, handle: lifecycle::Handle) -> Result<()> {
        if self.lifecycle.is_some() {
            return Err(Error::from_kind(Kind::FailedPrecondition).context(
                "a lifecycle is already attached, reuse it or create another dispatcher",
            ));
        }

        self.lifecycle = Some(handle);

        Ok(())
    }

    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub fn attach_journal(&mut self, store: Journal) -> Result<()> {
        if self.journal.is_some() {
            return Err(Error::from_kind(Kind::FailedPrecondition).context(
                "a journal is already attached, use a separate dispatcher for another journal",
            ));
        }

        self.journal = Some(Backend::new(store)?);

        Ok(())
    }

    pub fn record_history(&mut self) -> History {
        self.history.get_or_insert_with(history::new).clone()
    }

    pub fn set_group(&mut self, group: String) -> Result<()> {
        if group.trim().is_empty() {
            return Err(
                Error::from_kind(Kind::InvalidArgument).context("the application group is blank")
            );
        }

        if !self.routes.is_empty() || !self.requests.is_empty() {
            return Err(Error::from_kind(Kind::FailedPrecondition)
                .context("call set_application_group before registering handlers"));
        }

        self.group = group;

        Ok(())
    }

    pub fn set_policy<M: Message>(&mut self, policy: DeliveryPolicy) -> Result<()> {
        let id = TypeId::of::<M>();
        if M::KIND == MessageKind::Request || self.routes.iter().any(|r| r.message_type == id) {
            return Err(Error::from_kind(Kind::FailedPrecondition).context(
                "call set_policy for a command or event before registering its handlers",
            ));
        }

        policy::validate(policy)?;
        self.policies.insert(id, policy);

        Ok(())
    }

    pub fn handle<M: Message>(&mut self, handler: impl Handler<M>) -> Result<()> {
        if M::KIND == MessageKind::Request {
            let key = (M::TOPIC, M::VERSION);
            if self.requests.contains_key(&key) {
                return Err(conflict::<M>(&self.group));
            }

            self.requests.insert(key, Call::new::<M>(handler)?);

            return Ok(());
        }

        let policy = self.policy::<M>();
        self.routes.register::<M>(&self.group, handler, policy)?;
        self.register_memory();

        Ok(())
    }

    pub fn subscribe<E: Event>(&mut self, group: &str, handler: impl Handler<E>) -> Result<()> {
        let policy = self.policy::<E>();
        self.routes.register::<E>(group, handler, policy)?;
        self.register_memory();

        Ok(())
    }

    fn policy<M: Message>(&self) -> DeliveryPolicy {
        self.policies
            .get(&TypeId::of::<M>())
            .copied()
            .unwrap_or_else(DeliveryPolicy::for_message::<M>)
    }

    fn register_memory(&self) {
        if let Some(route) = self.routes.last() {
            self.memory.register(route.registration());
        }
    }
}
