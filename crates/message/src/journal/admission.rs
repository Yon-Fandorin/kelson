//! A request can expire or be cancelled before its journal write starts.

use std::{future::pending, sync::Arc, time::Instant};

use tokio_util::sync::CancellationToken;

use crate::{Clock, Error, Kind, lifecycle};

pub struct Call {
    pub clock: Arc<dyn Clock>,
    pub deadline: Instant,
    pub cancel: CancellationToken,
    pub service: Option<lifecycle::Handle>,
}

impl Call {
    pub fn rejection(&self) -> Option<Error> {
        if self.cancel.is_cancelled()
            || self
                .service
                .as_ref()
                .is_some_and(|s| s.phase() == lifecycle::Phase::Stopped)
        {
            Some(Error::from_kind(Kind::Cancelled))
        } else if self.clock.now() >= self.deadline {
            Some(Error::from_kind(Kind::DeadlineExceeded))
        } else {
            None
        }
    }

    pub async fn expired(&self) -> Error {
        let stopped = async {
            match &self.service {
                Some(s) => s.stopped().await,
                None => pending().await,
            }
        };

        tokio::select! {
            () = self.cancel.cancelled() => Error::from_kind(Kind::Cancelled),
            () = stopped => Error::from_kind(Kind::Cancelled),
            () = self.clock.sleep_until(self.deadline) => Error::from_kind(Kind::DeadlineExceeded),
        }
    }
}
