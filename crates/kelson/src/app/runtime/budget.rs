use std::{
    future, mem,
    time::{Duration, Instant},
};

use kelson_lifecycle::{Clock, SystemClock, TimeOverflow};

use super::{
    super::error::RunError,
    outcome::{Outcome, combine},
};
use crate::shutdown::Control;

pub struct Budget {
    limit: Limit,
    outcome: Outcome,
}

enum Limit {
    Unlimited,
    Until(Instant),
    Closed,
}

impl Budget {
    pub fn new(control: &Control, outcome: Outcome) -> Self {
        let mut budget = Self {
            limit: Limit::Unlimited,
            outcome,
        };
        if let (Some(start), Some(total)) = (control.handle.requested_at(), control.total) {
            if let Some(deadline) = start.checked_add(total) {
                budget.limit = Limit::Until(deadline);
            } else {
                budget.limit = Limit::Closed;
                budget.record(Err(RunError::Clock(TimeOverflow)));
            }
        }

        budget
    }

    // Poll even after expiry to collect results already available, including
    // a task that finished at the deadline or immediately after abort.
    pub async fn wait<F: Future>(&mut self, work: F) -> Option<F::Output> {
        let timer = async {
            match self.limit {
                Limit::Unlimited => future::pending().await,
                Limit::Until(deadline) => SystemClock.sleep_until(deadline).await,
                Limit::Closed => (),
            }
        };

        tokio::select! {
            biased;
            result = work => return Some(result),
            () = timer => {},
        }

        if !matches!(self.limit, Limit::Closed) {
            self.limit = Limit::Closed;
            self.record(Err(RunError::ShutdownDeadline));
        }

        None
    }

    pub fn remaining(&self, maximum: Duration) -> Duration {
        match self.limit {
            Limit::Unlimited => maximum,
            Limit::Until(deadline) => {
                maximum.min(deadline.saturating_duration_since(SystemClock.now()))
            },
            Limit::Closed => Duration::ZERO,
        }
    }

    pub fn record(&mut self, result: Outcome) {
        self.outcome = combine(self.take_result(), result);
    }

    pub fn take_result(&mut self) -> Outcome {
        mem::replace(&mut self.outcome, Ok(()))
    }
}
