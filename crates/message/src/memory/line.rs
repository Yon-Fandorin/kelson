//! A key has one eligible head across topics within a group.

use std::{
    collections::{BTreeSet, HashMap},
    time::SystemTime,
};

// Once claimed, a job precedes every unclaimed job until it leaves the key.
type Place = (bool, SystemTime, u64);

#[derive(Default)]
pub struct Lines {
    keys: HashMap<String, BTreeSet<Place>>,
}

impl Lines {
    // Returns whether the job is eligible and which previous head it displaced, if any.
    pub fn join(&mut self, key: Option<&str>, order: SystemTime, seq: u64) -> (bool, Option<u64>) {
        let Some(key) = key else {
            return (true, None);
        };

        let line = self.keys.entry(key.to_owned()).or_default();
        let old = line.first().copied();
        let place = (true, order, seq);
        line.insert(place);

        if old.is_none_or(|front| place < front) {
            (true, old.map(|(_, _, prior)| prior))
        } else {
            (false, None)
        }
    }

    pub fn claim(&mut self, key: &str, order: SystemTime, seq: u64) {
        if let Some(line) = self.keys.get_mut(key) {
            line.remove(&(true, order, seq));
            line.insert((false, order, seq));
        }
    }

    // Returns the next head only when the departing job was first.
    pub fn leave(&mut self, key: &str, order: SystemTime, seq: u64, run: u64) -> Option<u64> {
        let line = self.keys.get_mut(key)?;
        let place = (run == 0, order, seq);
        let head = line.first() == Some(&place);
        line.remove(&place);
        if line.is_empty() {
            self.keys.remove(key);
        } else if head && let Some(&(_, _, next)) = line.first() {
            return Some(next);
        }

        None
    }
}
