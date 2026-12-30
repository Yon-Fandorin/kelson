//! Bounds the time that a closing worker waits for PostgreSQL.

use std::{pin::Pin, task::Context};

use futures_util::future::BoxFuture;
use tokio::time;

use super::lane::Lane;
use crate::{
    Result,
    memory::Memory,
    postgres::attached::Attached,
    store::{LOCK_WAIT, Store},
};

pub struct Shutdown<'a> {
    pg: &'a Attached,
    grace: Pin<Box<time::Sleep>>,
    leases: Pin<Box<time::Sleep>>,
    aborted: Option<BoxFuture<'static, ()>>,
}

impl<'a> Shutdown<'a> {
    pub fn new(pg: &'a Attached) -> Self {
        Self {
            pg,
            grace: Box::pin(time::sleep(LOCK_WAIT)),
            leases: Box::pin(time::sleep_until(pg.last_deadline())),
            aborted: None,
        }
    }

    pub fn step(
        &mut self,
        cx: &mut Context<'_>,
        progress: bool,
        memory: &mut Lane<'_, Memory>,
        journal: &mut Lane<'_, impl Store>,
    ) {
        if progress {
            self.grace.as_mut().reset(time::Instant::now() + LOCK_WAIT);
        } else if self.grace.as_mut().poll(cx).is_ready() {
            journal.stop_claim();
            memory.results.detach_writes();
        }

        while self.aborted.is_none() && self.leases.as_mut().poll(cx).is_ready() {
            if let Some(until) = self.pg.running_until() {
                self.leases.as_mut().reset(until);
            } else {
                self.aborted = Some(journal.stop_results());
            }
        }
    }

    pub async fn flush(self) -> Result<()> {
        let cleanup = async {
            if let Some(aborted) = self.aborted {
                aborted.await;
            }

            self.pg.flush().await
        };

        match time::timeout(LOCK_WAIT, cleanup).await {
            Ok(result) => result,
            Err(_) => {
                tracing::warn!("timed out returning PostgreSQL leases");

                Ok(())
            },
        }
    }
}
