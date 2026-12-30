//! The state that every journal operation shares on the writer thread.

#[cfg(test)]
use std::cell::Cell;
use std::{
    cell::RefCell,
    collections::HashSet,
    sync::{Arc, atomic::AtomicBool},
    time::SystemTime,
};

use rusqlite::Connection;

use crate::{Result, journal::timestamp};

pub type Clock = Arc<dyn Fn() -> SystemTime + Send + Sync>;

pub struct Journal {
    pub db: Connection,
    pub clock: RefCell<Clock>,
    pub low_space: Arc<AtomicBool>,
    #[cfg(test)]
    pub fail_commit: Cell<Option<bool>>,
    pub warned: RefCell<HashSet<(&'static str, u32)>>,
}

impl Journal {
    pub fn now(&self) -> Result<i64> {
        timestamp(self.clock.borrow()())
    }
}
