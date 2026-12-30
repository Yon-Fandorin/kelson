//! Maps command IDs to their live deliveries and keeps the last final states.

use std::collections::{HashMap, VecDeque};

use crate::{CommandId, Status};

const FINISHED_LIMIT: usize = 10_000;

#[derive(Default)]
pub struct Commands {
    pub active: HashMap<CommandId, (String, u64)>,
    pub finished: HashMap<CommandId, Status>,
    order: VecDeque<CommandId>,
}

impl Commands {
    pub fn end(&mut self, id: CommandId, status: Status) {
        self.active.remove(&id);
        self.finished.insert(id, status);
        self.order.push_back(id);
        if self.order.len() > FINISHED_LIMIT
            && let Some(old) = self.order.pop_front()
        {
            self.finished.remove(&old);
        }
    }
}
