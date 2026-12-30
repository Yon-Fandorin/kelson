//! A single scheduler assigns handler slots across both stores.

use crate::{dispatch::Route, store::Slots};

pub struct Capacity {
    pub remaining: usize,
    used: Vec<usize>,
    releases: usize,
}

impl Capacity {
    pub fn new(routes: &[Route], limit: usize) -> Self {
        Self {
            remaining: limit,
            used: vec![0; routes.len()],
            releases: 1,
        }
    }

    pub fn available(&self, route: &Route) -> usize {
        self.remaining
            .min(route.available() - self.used[route.slots.route])
    }

    pub fn start(&mut self, index: usize) {
        self.remaining -= 1;
        self.used[index] += 1;
    }

    pub fn end(&mut self, index: usize) {
        self.remaining += 1;
        self.used[index] -= 1;
        self.releases += 1;
    }

    pub fn slots(&self, routes: &[Route], waiting: bool) -> Vec<Slots> {
        routes
            .iter()
            .map(|r| Slots {
                available: if waiting { 0 } else { self.available(r) },
                ..r.slots.clone()
            })
            .collect()
    }
}

// A partial offer becomes stale when another handler gives back a slot.
pub struct Scan {
    pub cursor: usize,
    again: Option<usize>,
}

impl Scan {
    pub const NEW: Self = Self {
        cursor: 0,
        again: Some(1),
    };

    pub fn reset(&mut self) {
        self.again = Some(0);
    }

    pub fn offer(
        &mut self,
        routes: &[Route],
        capacity: &Capacity,
        waiting: bool,
    ) -> Option<Vec<Slots>> {
        // Notifications and expiry bypass the capacity check.
        let after = self.again?;
        let busy = capacity.used.iter().any(|&n| n > 0);
        if busy
            && after > 0
            && (capacity.releases < after
                || waiting
                || routes.iter().all(|r| capacity.available(r) == 0))
        {
            return None;
        }

        let mut slots = capacity.slots(routes, waiting);
        slots.rotate_left(self.cursor);
        self.again = busy.then_some(capacity.releases + 1);

        Some(slots)
    }
}
