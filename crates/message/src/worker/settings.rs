//! What one run of the scheduler needs besides the stores.

use std::{sync::Arc, time::Duration};

use crate::{dispatch::Dispatch, store::ReadyAt};

pub struct Settings {
    pub dispatch: Arc<Dispatch>,
    pub limit: usize,
    pub poll_interval: Duration,
}

impl Settings {
    pub fn new(dispatch: Arc<Dispatch>) -> Self {
        Self {
            dispatch,
            limit: usize::MAX,
            poll_interval: Duration::from_secs(1),
        }
    }

    pub async fn wait(&self, next: Option<ReadyAt>) {
        let clock = &self.dispatch.clock;
        let mut delay = self.poll_interval;
        if let Some(next) = next {
            delay = delay.min(
                next.wall
                    .duration_since(clock.wall_time())
                    .unwrap_or_default(),
            );
            if let Some(at) = next.monotonic {
                delay = delay.min(at.saturating_duration_since(clock.now()));
            }
        }

        clock.sleep(delay).await;
    }
}
