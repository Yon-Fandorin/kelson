//! Limits on how often requests start.

use std::{
    collections::VecDeque,
    fmt, future,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use crate::Clock;

/// Limits how many requests can start in a sliding window.
///
/// Clones share the same count within one process. Use
/// [a client limit](crate::HttpClientBuilder::rate_limit) for all requests to an API and
/// [a request limit](crate::RequestBuilder::rate_limit) for a particular operation.
/// Each attempt, including a retry, counts once against every applicable limit.
///
/// Waiting requests can start in any order. A request needs room in every limit at once.
/// If other requests take turns filling those limits, it can wait indefinitely.
/// Wrap `send()` in `tokio::time::timeout` to bound the wait. Cancelling a request
/// while it waits costs no slot.
/// The server may receive requests closer together than they started, so leave some
/// room below a strict limit.
///
/// After a wait the client prefers the source's current token, then a token it already
/// holds if still valid. Three expirations in a row end the attempt with
/// [`Error::Token`](crate::Error::Token).
///
/// ```
/// use std::time::Duration;
/// use kelson_http_client::{Auth, Error, HttpClient, RateLimit};
///
/// fn client() -> Result<HttpClient, Error> {
///     HttpClient::builder("https://api.example.com", Auth::none())
///         .rate_limit(&RateLimit::new(100, Duration::from_secs(60)))
///         // Leave at least 200 ms between starts.
///         .rate_limit(&RateLimit::new(1, Duration::from_millis(200)))
///         .build()
/// }
/// ```
#[derive(Clone)]
pub struct RateLimit {
    shared: Arc<Shared>,
}

struct Shared {
    requests: usize,
    window: Duration,
    // Keep at most `requests` start times, oldest first.
    starts: Mutex<VecDeque<Instant>>,
}

impl RateLimit {
    /// Allows up to `requests` starts in any interval of length `window`. Zero means one request.
    ///
    /// If the end of a full window is beyond the clock's range, the limit stays full.
    #[must_use]
    pub fn new(requests: usize, window: Duration) -> Self {
        Self {
            shared: Arc::new(Shared {
                requests: requests.max(1),
                window,
                starts: Mutex::default(),
            }),
        }
    }

    fn starts(&self) -> MutexGuard<'_, VecDeque<Instant>> {
        self.shared
            .starts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    // Only a deadline beyond the clock's range gives None.
    fn free_at(&self, starts: &VecDeque<Instant>, now: Instant) -> Option<Instant> {
        if starts.len() < self.shared.requests {
            return Some(now);
        }

        starts.front()?.checked_add(self.shared.window)
    }
}

impl fmt::Debug for RateLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RateLimit")
            .field("requests", &self.shared.requests)
            .field("window", &self.shared.window)
            .finish_non_exhaustive()
    }
}

/// All limits of one request.
pub struct Limits(Vec<RateLimit>);

impl Limits {
    pub fn new(client: &[RateLimit], mut request: Vec<RateLimit>) -> Self {
        request.extend_from_slice(client);

        // Lock each limit once, in the same order for every request, to avoid deadlocks.
        request.sort_by_key(|limit| Arc::as_ptr(&limit.shared));
        request.dedup_by_key(|limit| Arc::as_ptr(&limit.shared));

        Self(request)
    }

    // Returns true after sleeping. Another request can take the slot, so check again on wake.
    pub async fn wait_if_full(&self, clock: &dyn Clock) -> bool {
        if self.0.is_empty() {
            return false;
        }

        let now = clock.now();
        let free_at = self.0.iter().try_fold(now, |latest, limit| {
            let at = limit.free_at(&limit.starts(), now)?;
            Some(latest.max(at))
        });

        match free_at {
            Some(at) if at > now => {
                clock.sleep_until(at).await;
                true
            },
            Some(_) => false,
            None => future::pending().await,
        }
    }

    // Counts a request that starts now, or returns false if a limit has no room.
    pub fn try_start(&self, clock: &dyn Clock) -> bool {
        let mut held: Vec<_> = self.0.iter().map(|limit| (limit, limit.starts())).collect();
        // Read the clock under all locks so concurrent starts stay in time order.
        let now = clock.now();
        if held
            .iter()
            .any(|(limit, starts)| limit.free_at(starts, now).is_none_or(|at| at > now))
        {
            return false;
        }

        for (limit, starts) in &mut held {
            if starts.len() == limit.shared.requests {
                starts.pop_front();
            }
            starts.push_back(now);
        }

        true
    }
}

#[cfg(test)]
mod tests;
