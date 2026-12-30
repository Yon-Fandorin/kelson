//! Everything behind the lock of the memory queue.

use std::{collections::HashMap, time::SystemTime};

use super::{commands::Commands, group::Group, ready::Now};
use crate::{
    Error, Kind, MessageKind, Queue, Result, history,
    store::{Commit, Entry, Finish, Stored},
};

#[derive(Default)]
pub struct State {
    pub groups: HashMap<String, Group>,
    pub commands: Commands,
    pub sequence: u64,
    appended: Option<SystemTime>,
}

impl State {
    pub fn validate(&self, messages: &[Entry]) -> Result<()> {
        for msg in messages {
            if let Some(group) = &msg.target
                && !self
                    .groups
                    .get(group)
                    .is_some_and(|g| g.accepts(&msg.meta, MessageKind::Command))
            {
                return Err(Error::from_kind(Kind::NotFound).context("no command handler"));
            }
        }

        Ok(())
    }

    pub fn append(&mut self, messages: Vec<Entry>, now: Now) -> Vec<Stored> {
        let appended = self.appended.map_or(now.wall, |last| last.max(now.wall));
        let mut stored = Vec::with_capacity(messages.len());
        for mut msg in messages {
            self.sequence += 1;
            let seq = self.sequence;
            let receipt = Stored {
                id: msg.meta.id,
                seq,
            };
            msg.meta.seq = Some(receipt.seq);
            msg.queue = Some(Queue::Memory);
            if msg.history.is_some() {
                history::record_entry(msg.clone(), Queue::Memory, seq);
                msg.history = None;
            }

            let id = msg.meta.id;
            match &msg.target {
                Some(group) => {
                    self.commands.active.insert(id, (group.clone(), seq));
                    if let Some(queue) = self.groups.get_mut(group) {
                        self.appended = Some(appended);
                        queue.insert(seq, msg, appended);
                    }
                },
                None => {
                    for group in self
                        .groups
                        .values_mut()
                        .filter(|g| g.accepts(&msg.meta, MessageKind::Event))
                    {
                        self.appended = Some(appended);
                        group.insert(seq, msg.clone(), appended);
                    }
                },
            }

            stored.push(receipt);
        }

        stored
    }

    pub fn finish(&mut self, result: Finish, now: Now) -> Result<Commit> {
        let Finish {
            lease,
            block_key,
            outcome,
        } = result;
        let Some(group) = self.groups.get_mut(&lease.group) else {
            return Ok(Commit::Lost);
        };

        let Some((status, messages, blocks_key)) =
            group.finish(&lease, outcome, block_key, now, &mut self.commands)?
        else {
            return Ok(Commit::Lost);
        };

        let outputs = if messages.is_empty() {
            Vec::new()
        } else {
            self.append(messages, now)
        };

        Ok(Commit::Stored {
            status,
            blocks_key,
            replacement: None,
            outputs,
        })
    }
}
