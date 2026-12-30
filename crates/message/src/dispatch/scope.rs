//! State of one invocation, from its input and limits to the outputs it stages.

use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{state::Dispatch, stream::Stream};
#[cfg(feature = "postgres")]
use crate::postgres::work::Work;
use crate::{Error, Kind, Meta, Result, lifecycle, policy, store::Entry};

#[derive(Default)]
pub struct Output {
    pub staged: Vec<Entry>,
    pub after_commit: Vec<Entry>,
    pub snooze: Option<Duration>,
    #[cfg(feature = "postgres")]
    pub journal_route: Option<usize>,
    #[cfg(feature = "postgres")]
    pub work: Option<Box<Work>>,
}

pub struct Scope {
    pub app: Arc<Dispatch>,
    pub stream: Stream,
    // A nested call may still be committing after its caller has been dropped.
    pub permit: Option<Arc<lifecycle::Permit>>,
    pub meta: Meta,
    pub journal: bool,
    pub cancel: CancellationToken,
    pub deadline: Option<Instant>,
    pub expires_at: Option<SystemTime>,
    pub output: Output,
}

impl Scope {
    // The nil ID tells work that the application owns from a handler invocation.
    pub fn application(app: Arc<Dispatch>) -> Self {
        let id = Uuid::nil();
        let meta = Meta {
            id,
            source: app.source.clone(),
            topic: "",
            version: 0,
            key: None,
            seq: None,
            time: app.clock.wall_time(),
            correlation_id: id,
            causation_id: None,
            attempt: 0,
        };
        let journal = app.has_journal();

        Self {
            app,
            stream: Stream::Local(Vec::new()),
            permit: None,
            meta,
            journal,
            cancel: CancellationToken::new(),
            deadline: None,
            expires_at: None,
            output: Output::default(),
        }
    }

    pub fn check_start(&self) -> Result<()> {
        if self
            .app
            .lifecycle
            .as_ref()
            .is_some_and(|service| service.phase() == lifecycle::Phase::Stopped)
        {
            return Err(Error::from_kind(Kind::Cancelled));
        }

        self.check_limits()
    }

    pub fn check_limits(&self) -> Result<()> {
        if self.cancel.is_cancelled() {
            return Err(Error::from_kind(Kind::Cancelled));
        }

        let clock = &self.app.clock;
        if self.deadline.is_some_and(|at| at <= clock.now())
            || self.expires_at.is_some_and(|at| at <= clock.wall_time())
        {
            return Err(Error::from_kind(Kind::DeadlineExceeded));
        }

        Ok(())
    }

    pub async fn cancelled(&self) {
        match &self.app.lifecycle {
            Some(service) => tokio::select! {
                () = service.stopped() => {},
                () = self.cancel.cancelled() => {},
            },
            None => self.cancel.cancelled().await,
        }
    }

    pub fn snooze(&mut self, delay: Duration) -> Result<()> {
        if self.meta.seq.is_none() {
            return Err(Error::from_kind(Kind::FailedPrecondition)
                .context("snooze requires a queued delivery"));
        }

        if delay.is_zero() || delay > policy::MAX_DELAY {
            return Err(Error::from_kind(Kind::InvalidArgument)
                .context("snooze delay must be positive and at most 36500 days"));
        }

        self.output.snooze = Some(delay);

        Ok(())
    }
}
