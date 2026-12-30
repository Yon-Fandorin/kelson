//! Entry points of the memory queue. Each one takes the lock once.

use std::{
    future::ready,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use kelson_time::Clock;
use tokio::sync::Notify;

use super::{group::Group, ready::Now, state::State};
use crate::{
    CancelDecision, CommandId, Error, Kind, Result, Status, rejection,
    store::{
        Accepted, Batch, Commit, Entry, Finish, Lease, ReadyAt, Registration, Slots, Store, Stored,
        Submit,
    },
};

pub struct Memory {
    clock: Arc<dyn Clock>,
    changed: Notify,
    state: Mutex<State>,
}

impl Memory {
    pub fn new(clock: Arc<dyn Clock>, routes: impl IntoIterator<Item = Registration>) -> Self {
        let memory = Self {
            clock,
            changed: Notify::new(),
            state: Mutex::default(),
        };
        for route in routes {
            memory.register(route);
        }

        memory
    }

    // A context can publish a volatile event before the first asynchronous dispatcher call.
    pub fn has_entries(&self) -> bool {
        self.state().sequence != 0
    }

    pub fn register(&self, route: Registration) {
        let mut state = self.state();
        state.groups.entry(route.group).or_default().register(
            route.topic,
            route.version,
            route.kind,
            route.ordering,
        );
    }

    pub fn enqueue(&self, messages: Vec<Entry>) -> Result<Vec<Stored>> {
        let now = self.now();
        let mut state = self.state();
        state.validate(&messages)?;
        let stored = state.append(messages, now);
        drop(state);
        self.changed.notify_waiters();

        Ok(stored)
    }

    pub fn status(&self, id: CommandId) -> Option<Status> {
        let state = self.state();
        if let Some((name, seq)) = state.commands.active.get(&id) {
            return state.groups.get(name)?.status(*seq);
        }

        state.commands.finished.get(&id).copied()
    }

    pub fn begin_forward(&self, lease: &Lease) -> bool {
        let now = self.now();

        self.state()
            .groups
            .get_mut(&lease.group)
            .is_some_and(|group| group.begin_forward(lease, now))
    }

    pub fn release_dead(&self, name: &str, id: CommandId) -> Result<()> {
        let mut state = self.state();
        let State {
            groups, commands, ..
        } = &mut *state;
        let group = groups
            .get_mut(name)
            .ok_or_else(|| rejection::missing(name, id))?;
        group.release_dead(name, id, commands)?;
        drop(state);
        self.changed.notify_waiters();

        Ok(())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> Now {
        Now {
            wall: self.clock.wall_time(),
            mono: self.clock.now(),
        }
    }
}

impl Store for Memory {
    fn changed(&self) -> &Notify {
        &self.changed
    }

    fn submit(&self, request: Submit) -> impl Future<Output = Result<Accepted>> + Send + 'static {
        ready(match request {
            Submit::New {
                messages,
                once: None,
                max_outstanding: None,
            }
            | Submit::FollowUp(messages) => self.enqueue(messages).map(Accepted::Inserted),
            Submit::New { .. } => Err(Error::from_kind(Kind::FailedPrecondition)
                .context("keyed and capacity-limited submissions require a journal")),
        })
    }

    async fn claim(&self, slots: Vec<Slots>, total: usize) -> Result<Batch> {
        let now = self.now();
        let mut state = self.state();
        let State {
            groups, commands, ..
        } = &mut *state;
        let mut batch = Batch::default();
        for (name, group) in groups.iter_mut() {
            group.expire(name, now, commands, &mut batch.expired);
        }

        for slot in &slots {
            if batch.claimed.len() == total {
                break;
            }

            if let Some(group) = groups.get_mut(&slot.group) {
                group.claim(slot, total, now, &mut batch.claimed);
            }
        }

        drop(state);
        batch.expired.retain(|delivery| {
            let requested = slots.iter().any(|slot| {
                slot.matches(&delivery.group, delivery.meta.topic, delivery.meta.version)
            });
            if !requested {
                tracing::debug!(id = %delivery.meta.id, group = %delivery.group, topic = delivery.meta.topic,
                    version = delivery.meta.version, "unrequested delivery expired");
            }

            requested
        });

        Ok(batch)
    }

    async fn finish(&self, results: Vec<Finish>) -> Result<Vec<Commit>> {
        let mut commits = Vec::with_capacity(results.len());
        let now = self.now();
        let mut state = self.state();
        for result in results {
            commits.push(state.finish(result, now)?);
        }

        drop(state);
        self.changed.notify_waiters();

        Ok(commits)
    }

    fn release(&self, lease: Lease) {
        let mut state = self.state();
        let State {
            groups, commands, ..
        } = &mut *state;
        if let Some(group) = groups.get_mut(&lease.group) {
            group.release(&lease, commands);
        }

        drop(state);
        self.changed.notify_waiters();
    }

    async fn cancel(&self, id: CommandId) -> Result<Option<CancelDecision>> {
        let now = self.now();
        let mut state = self.state();
        let State {
            groups, commands, ..
        } = &mut *state;
        let Some((name, seq)) = commands.active.get(&id) else {
            return Ok(commands.finished.get(&id).map(|status| match status {
                Status::Cancelled => CancelDecision::Cancelled,
                _ => CancelDecision::TooLate,
            }));
        };

        let group = groups
            .get_mut(name)
            .ok_or_else(|| Error::msg("unknown command group"))?;
        let decision = group.cancel(*seq, now, commands)?;
        drop(state);
        self.changed.notify_waiters();

        Ok(Some(decision))
    }

    async fn next_ready(&self, free: Vec<Slots>) -> Result<Option<ReadyAt>> {
        let state = self.state();
        let mut wall = state.groups.values().filter_map(Group::expiry).min();
        let mut monotonic = None;
        for slot in free {
            if slot.available > 0
                && let Some(group) = state.groups.get(&slot.group)
            {
                group.next_ready(&slot, &mut wall, &mut monotonic);
            }
        }

        Ok(wall.map(|wall| ReadyAt { wall, monotonic }))
    }
}
