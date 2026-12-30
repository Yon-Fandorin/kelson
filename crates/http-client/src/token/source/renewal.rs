//! Runs one renewal to completion even if the caller drops its request.

use std::{panic::resume_unwind, sync::Arc, time::Duration};

use tokio::sync::OwnedMutexGuard;
use tracing::Instrument;

use super::{RENEWAL_LIMIT, SAVING_LIMIT, Shared, state::State, store_failure};
use crate::{
    Error, Token,
    error::{Failure, SourceError},
};

// Requests that arrive this soon after a failure get the same failure.
const FAILURE_PAUSE: Duration = Duration::from_secs(1);

impl Shared {
    pub async fn current_or_new(self: &Arc<Self>) -> Result<Token, Error> {
        let state = Arc::clone(&self.state).lock_owned().await;
        let clock = &self.clock;
        if let Some(token) = state.current(clock.wall_time()) {
            return Ok(token.clone());
        }

        if let Some(failure) = state.recent_failure(clock.now()) {
            return state
                .old_or(failure, clock.wall_time())
                .map_err(Error::from);
        }

        // The task owns the lock, so a dropped request cannot lose a refresh token that works once.
        match tokio::spawn(Arc::clone(self).renew(state).in_current_span()).await {
            Ok(result) => result.map_err(Error::from),
            Err(error) => match error.try_into_panic() {
                Ok(panic) => resume_unwind(panic),
                Err(error) => Err(Error::Token(Arc::new(error))),
            },
        }
    }

    async fn renew(self: Arc<Self>, mut state: OwnedMutexGuard<State>) -> Result<Token, Failure> {
        let result = self.try_renew(&mut state).await;
        let Err(failure) = result else {
            return result;
        };

        let clock = &self.clock;
        let now = clock.now();
        let until = failure
            .retry_after()
            .and_then(|wait| now.checked_add(wait.max(FAILURE_PAUSE)))
            .or_else(|| now.checked_add(FAILURE_PAUSE));
        state.fail(failure.clone(), until);

        let status = failure.status();
        let old = state.old_or(failure, clock.wall_time());
        if old.is_ok() {
            tracing::warn!(status, "cannot renew the token; using the old one for now");
        }

        old
    }

    async fn try_renew(&self, state: &mut State) -> Result<Token, Failure> {
        let Shared {
            issue,
            store,
            clock,
            ..
        } = self;
        let deadline = clock.now().checked_add(RENEWAL_LIMIT);

        // Hold the store lock through the save so the next reader sees the new refresh token.
        let _guard;
        if let Some(store) = store {
            _guard = self
                .until(deadline, RENEWAL_LIMIT, store.lock())
                .await
                .map_err(store_failure)?;
            let stored = self
                .until(deadline, RENEWAL_LIMIT, store.load())
                .await
                .map_err(store_failure)?;
            state.adopt(stored, clock.wall_time());
            if let Some(token) = state.current(clock.wall_time()) {
                return Ok(token.clone());
            }
        }

        let issuing = issue(state.previous(), Arc::clone(clock));
        let issued = self.until(deadline, RENEWAL_LIMIT, issuing).await?;
        let token = state.accept(issued, clock.wall_time());
        tracing::debug!("renewed the token");

        if let Some(store) = store {
            let saving = store.save(Some(&token));
            match self.within(SAVING_LIMIT, saving).await {
                Ok(()) => state.saved(),
                Err(_) => tracing::error!(
                    "cannot save the new token; the user may have to sign in after a restart"
                ),
            }
        }

        // Issuing and saving may take longer than a short token lives.
        if token.expires_at.is_some_and(|at| at <= clock.wall_time()) {
            return Err(SourceError::Expired.into());
        }

        Ok(token)
    }
}
