//! Gets a token once for all requests that wait for it.

mod renewal;
mod state;

use std::{
    fmt,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use kelson_time::SystemClock;
use tokio::sync::Mutex;

use self::state::State;
use super::store::{AnyStore, TokenStore};
use crate::{
    BoxError, Clock, Error, Token,
    error::{Failure, SourceError},
};

// The store lock, the read and the token request share this limit.
const RENEWAL_LIMIT: Duration = Duration::from_secs(30);
// Requests wait for the store to save a new token.
const SAVING_LIMIT: Duration = Duration::from_secs(5);

type Issue = Box<dyn Fn(Option<Token>, Arc<dyn Clock>) -> Issuing + Send + Sync>;
type Issuing = Pin<Box<dyn Future<Output = Result<Token, BoxError>> + Send>>;

/// Gets a token on demand and shares it across requests.
///
/// A request triggers renewal 30 seconds before expiry, or halfway through the remaining
/// lifetime if the token had less than a minute left when received. A token with no expiry
/// lasts until the API refuses it or you call [`Token::reject`]. The source treats a newly
/// issued token that already looks expired the same way. To reject it instead, return an
/// error from your issuer.
///
/// Clones share the token. Create one source, with a store of its own, for each account and clone
/// it for every client that uses the token. To share a store across sources or processes,
/// implement [`TokenStore::lock`] so that only one source renews the token at a time.
///
/// Requests wait for renewal. If it fails, they can use the old token unless the API refused
/// it or it has expired by then. A token can expire during the 30-second wait. If saving a
/// new token fails, this source keeps using it, but other processes cannot see it.
///
/// Dropping the request that started a renewal lets the renewal finish as long as its Tokio
/// runtime keeps running. If you share a source across runtimes, keep them all running.
/// Pausing one during renewal can leave requests on the others waiting indefinitely.
#[derive(Clone)]
pub struct TokenSource {
    shared: Arc<Shared>,
}

struct Shared {
    issue: Issue,
    store: Option<Box<dyn AnyStore>>,
    clock: Arc<dyn Clock>,
    // Identifies the sign-in that a request belongs to across retries.
    login: AtomicU64,
    state: Arc<Mutex<State>>,
}

impl TokenSource {
    /// Gets tokens from a function, for an API that does not follow OAuth 2.0.
    ///
    /// The function receives the previous token, if any. One call runs at a time. The 30-second
    /// timeout covers locking and reading the store, issuing the token and any wait for a
    /// [`RateLimit`](crate::RateLimit).
    ///
    /// After a failure the source waits one second before calling the function again.
    /// Use [`Error::retry_token_after`] to report a longer delay. [`OAuth2`](crate::OAuth2)
    /// reads `Retry-After` automatically. Sharing a rate limit with a gap over 30 seconds
    /// can cause [`token`](Self::token) to time out while waiting for a slot.
    ///
    /// Return [`Error::SignInRequired`] as the error if only the user can fix the problem. If you
    /// wrap a `reqwest::Error` in an error of your own, convert it with [`Error::from`] first,
    /// since its text and `Debug` output have the whole URL.
    pub fn builder<F, Fut>(issue: F) -> TokenSourceBuilder
    where
        F: Fn(Option<Token>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Token, BoxError>> + Send + 'static,
    {
        TokenSourceBuilder::new(None, Arc::new(SystemClock), move |previous, _| {
            issue(previous)
        })
    }

    /// Returns a token that works now, for uses other than an [`HttpClient`](crate::HttpClient).
    ///
    /// If the server refuses it, call [`Token::reject`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] or [`Error::Token`] if there is none, and
    /// [`Error::SignInChanged`] if the user signed in or out meanwhile.
    ///
    /// # Panics
    ///
    /// Panics if renewal starts outside a Tokio runtime. The default clock also needs the
    /// Tokio timer enabled when renewal waits. If the renewal task panics, the request that
    /// started it resumes the panic.
    pub async fn token(&self) -> Result<Token, Error> {
        self.token_of(self.login()).await
    }

    /// Saves `token` and uses it from the next request on, for example after a sign-in.
    ///
    /// This call waits for any renewal to finish. Requests that started earlier or during that
    /// wait cannot retry as the new user. A request still waiting for its first token fails with
    /// [`Error::SignInChanged`]. Use a separate source and store for each account.
    ///
    /// Without this call, a token that another process saved is used from the next renewal on.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Token`] if the store fails. The next request then reads the store again,
    /// and the previous sign-in goes on if it is still there.
    ///
    /// # Panics
    ///
    /// With the default clock, waiting for the store panics outside a Tokio runtime or if
    /// its timer is disabled.
    pub async fn replace(&self, token: Token) -> Result<(), Error> {
        self.put(Some(token)).await
    }

    /// Forgets the token here and in the store, for example after a sign-out.
    ///
    /// A user must sign in again, even if the source started with a refresh token from the
    /// settings. A source that needs no user issues a new token. This call does not revoke the
    /// token on the server. The same rules for pending requests apply as for
    /// [`replace`](Self::replace).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Token`] if the store fails. The next request then reads the store again,
    /// and the sign-in goes on if it is still there.
    ///
    /// # Panics
    ///
    /// With the default clock, waiting for the store panics outside a Tokio runtime or if
    /// its timer is disabled.
    pub async fn clear(&self) -> Result<(), Error> {
        self.put(None).await
    }

    async fn put(&self, token: Option<Token>) -> Result<(), Error> {
        // Stop requests already waiting for a renewal before we queue for the lock.
        self.shared.login.fetch_add(1, Ordering::SeqCst);
        let mut state = self.shared.state.lock().await;
        // A request that started in the gap could have picked up the old token.
        // Invalidate its number too, so it cannot retry as the new user.
        self.shared.login.fetch_add(1, Ordering::SeqCst);

        if let Some(store) = &self.shared.store {
            // Another source may change the store even if we time out waiting for its lock.
            state.begin_replacing();
            let _guard = self
                .shared
                .within(RENEWAL_LIMIT, store.lock())
                .await
                .map_err(store_failure)?;
            self.shared
                .within(SAVING_LIMIT, store.save(token.as_ref()))
                .await
                .map_err(store_failure)?;
        }

        state.replace(token, self.shared.clock.wall_time());

        Ok(())
    }

    pub(crate) fn login(&self) -> u64 {
        self.shared.login.load(Ordering::SeqCst)
    }

    // Wait for any renewal already in progress without starting one.
    pub(crate) async fn current(&self) -> Option<Token> {
        let state = self.shared.state.lock().await;
        state.current(self.shared.clock.wall_time()).cloned()
    }

    // Returns the token of the sign-in with this number, or an error if another one has begun.
    pub(crate) async fn token_of(&self, login: u64) -> Result<Token, Error> {
        let token = self.shared.current_or_new().await;
        // This also hides a failure of the previous sign-in, which the user has dealt with.
        if self.login() != login {
            return Err(Error::SignInChanged);
        }

        token
    }

    pub(crate) fn clock(&self) -> &Arc<dyn Clock> {
        &self.shared.clock
    }
}

// A store may need its own sign-in. Only the issuer can reject this account's refresh token.
fn store_failure(failure: Failure) -> Failure {
    let (Failure::SignInRequired(cause) | Failure::Other(cause)) = failure;
    Failure::Other(cause)
}

impl Shared {
    async fn within<T>(
        &self,
        limit: Duration,
        work: impl Future<Output = Result<T, BoxError>>,
    ) -> Result<T, Failure> {
        let deadline = self.clock.now().checked_add(limit);

        self.until(deadline, limit, work).await
    }

    async fn until<T>(
        &self,
        deadline: Option<Instant>,
        limit: Duration,
        work: impl Future<Output = Result<T, BoxError>>,
    ) -> Result<T, Failure> {
        let Some(deadline) = deadline else {
            return Ok(work.await?);
        };

        tokio::select! {
            biased;
            result = work => Ok(result?),
            () = self.clock.sleep_until(deadline) => {
                Err(SourceError::TimedOut(limit).into())
            },
        }
    }
}

impl fmt::Debug for TokenSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenSource").finish_non_exhaustive()
    }
}

/// Settings of a [`TokenSource`].
#[must_use = "a builder does nothing until it is built"]
pub struct TokenSourceBuilder {
    issue: Issue,
    initial: Option<Token>,
    store: Option<Box<dyn AnyStore>>,
    clock: Arc<dyn Clock>,
}

impl TokenSourceBuilder {
    pub(crate) fn new<F, Fut>(initial: Option<Token>, clock: Arc<dyn Clock>, issue: F) -> Self
    where
        F: Fn(Option<Token>, Arc<dyn Clock>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Token, BoxError>> + Send + 'static,
    {
        Self {
            issue: Box::new(move |previous, clock| Box::pin(issue(previous, clock))),
            initial,
            store: None,
            clock,
        }
    }

    /// Keeps the token in `store`, so that it outlives the process.
    ///
    /// Before each renewal the source reads the store. If the contents have changed since its
    /// last read or successful save, the source adopts the change, including a sign-out.
    /// Otherwise it keeps the token in memory, which may be newer if a save failed.
    pub fn store(mut self, store: impl TokenStore) -> Self {
        self.store = Some(Box::new(store));
        self
    }

    /// Reads the time from `clock`, for tests.
    ///
    /// A client that uses this source also waits on it between attempts.
    pub fn clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// Creates the source. Nothing is sent until a token is needed.
    #[must_use]
    pub fn build(self) -> TokenSource {
        TokenSource {
            shared: Arc::new(Shared {
                issue: self.issue,
                store: self.store,
                clock: self.clock,
                login: AtomicU64::new(0),
                state: Arc::new(Mutex::new(State::new(self.initial))),
            }),
        }
    }
}

impl fmt::Debug for TokenSourceBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenSourceBuilder").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
