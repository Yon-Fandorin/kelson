//! Collects the messages from one invocation in its outbox.

use std::num::NonZeroU64;

use super::{SendOptions, scope::Scope};
use crate::{Command, CommandId, Envelope, Error, Event, Kind, Result, store::Entry};

impl Scope {
    pub fn send_with<C: Command>(&mut self, command: C, options: SendOptions) -> Result<CommandId> {
        let message = self.app.encode(command, Some(&self.meta), options)?;
        let id = message.meta.id;
        self.commands::<C>().push(message);

        Ok(id)
    }

    pub fn send_all<C: Command>(
        &mut self,
        commands: impl IntoIterator<Item = C>,
    ) -> Result<Vec<CommandId>> {
        let batch = commands
            .into_iter()
            .map(|c| self.app.encode(c, Some(&self.meta), SendOptions::default()))
            .collect::<Result<Vec<_>>>()?;
        let ids = batch.iter().map(|m| m.meta.id).collect();
        self.commands::<C>().extend(batch);

        Ok(ids)
    }

    pub fn publish<E: Event>(&mut self, event: E) -> Result<()> {
        let message = self
            .app
            .encode(event, Some(&self.meta), SendOptions::default())?;
        if E::DURABLE {
            self.output.staged.push(message);
        } else {
            let _permit = if self.meta.id.is_nil() {
                self.app.admit()?
            } else {
                None
            };

            self.app.memory.enqueue(vec![message])?;
        }

        Ok(())
    }

    pub fn outbox(&self) -> impl Iterator<Item = Envelope> {
        self.output
            .staged
            .iter()
            .chain(&self.output.after_commit)
            .map(Entry::to_envelope)
    }

    pub async fn commit(self, max: Option<NonZeroU64>) -> Result<()> {
        if !self.meta.id.is_nil() {
            return Err(Error::from_kind(Kind::FailedPrecondition).context(
                "the worker commits handler messages, call commit only on a context from app.cx()",
            ));
        }

        let permit = self.app.admit()?;

        self.app
            .commit(self.output, max, None, permit, None)
            .await
            .map(drop)
    }

    fn commands<C: Command>(&mut self) -> &mut Vec<Entry> {
        if !C::DURABLE && self.journal {
            &mut self.output.after_commit
        } else {
            &mut self.output.staged
        }
    }
}
