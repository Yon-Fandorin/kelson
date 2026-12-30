//! What both lanes share while the scheduler runs.

use tokio_util::sync::CancellationToken;

use super::slots::Capacity;
use crate::{Delivery, Queue};

pub struct Schedule<'a, J> {
    pub journal: Option<&'a J>,
    pub commits: usize,
    pub capacity: Capacity,
    pub turn: Queue,
    pub report: Option<Vec<Delivery>>,
    pub stop: &'a CancellationToken,
}

impl<J> Schedule<'_, J> {
    pub fn closing(&self) -> bool {
        self.stop.is_cancelled()
    }
}
