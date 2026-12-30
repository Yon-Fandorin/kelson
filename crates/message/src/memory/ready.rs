//! Only a route's unblocked jobs enter these indexes. Either clock can make a delay due.

use std::{
    collections::BTreeSet,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use crate::store::ReadyAt;

#[derive(Clone, Copy)]
pub struct Now {
    pub wall: SystemTime,
    pub mono: Instant,
}

#[derive(Default)]
pub struct Ready {
    immediate: BTreeSet<u64>,
    wall: BTreeSet<(SystemTime, u64)>,
    mono: BTreeSet<(Instant, u64)>,
}

impl Ready {
    pub fn insert(&mut self, seq: u64, due: Option<ReadyAt>) {
        if let Some(due) = due {
            self.wall.insert((due.wall, seq));
            if let Some(at) = due.monotonic {
                self.mono.insert((at, seq));
            }
        } else {
            self.immediate.insert(seq);
        }
    }

    pub fn remove(&mut self, seq: u64, due: Option<ReadyAt>) {
        if let Some(due) = due {
            self.wall.remove(&(due.wall, seq));
            if let Some(at) = due.monotonic {
                self.mono.remove(&(at, seq));
            }
        } else {
            self.immediate.remove(&seq);
        }
    }

    pub fn first(&self, now: Now) -> Option<u64> {
        // A steady stream of new jobs must not starve an older retry.
        let wall = self.wall.first().filter(|(at, _)| *at <= now.wall);
        let mono = self.mono.first().filter(|(at, _)| *at <= now.mono);

        [
            self.immediate.first().copied(),
            wall.map(|&(_, seq)| seq),
            mono.map(|&(_, seq)| seq),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    pub fn next(&self, wall: &mut Option<SystemTime>, mono: &mut Option<Instant>) {
        if !self.immediate.is_empty() {
            *wall = Some(UNIX_EPOCH);
        } else if let Some(&(at, _)) = self.wall.first() {
            *wall = Some(wall.map_or(at, |old| old.min(at)));
        }

        if let Some(&(at, _)) = self.mono.first() {
            *mono = Some(mono.map_or(at, |old| old.min(at)));
        }
    }
}
