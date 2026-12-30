//! What a source knows about its token between renewals.

use std::time::{Duration, Instant, SystemTime};

use crate::{Token, error::Failure};

const EARLY: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct State {
    token: Option<Token>,
    // Time from which `token` should be renewed. Without it, `token` is used until it is refused.
    renew_at: Option<SystemTime>,
    // The last value read from the store or successfully saved to it.
    stored: Option<Token>,
    // An interrupted sign-in or sign-out may have changed the store.
    needs_reload: bool,
    // Requests share the failure until this deadline.
    failure: Option<(Instant, Failure)>,
}

impl State {
    pub fn new(initial: Option<Token>) -> Self {
        let renew_at = initial.as_ref().and_then(|token| token.expires_at);
        Self {
            token: initial,
            renew_at,
            ..Self::default()
        }
    }

    // Returns the token unless it is time to renew it.
    pub fn current(&self, now: SystemTime) -> Option<&Token> {
        self.usable()
            .filter(|_| self.renew_at.is_none_or(|at| now < at))
    }

    pub fn recent_failure(&self, now: Instant) -> Option<Failure> {
        let (until, failure) = self.failure.as_ref()?;

        (now < *until).then(|| failure.clone())
    }

    // Returns the token if it still works although it should have been renewed.
    pub fn old_or(&self, failure: Failure, now: SystemTime) -> Result<Token, Failure> {
        self.usable()
            .filter(|token| token.expires_at.is_none_or(|at| now < at))
            .cloned()
            .ok_or(failure)
    }

    fn usable(&self) -> Option<&Token> {
        self.token
            .as_ref()
            .filter(|token| !self.needs_reload && !token.is_refused())
    }

    pub fn previous(&self) -> Option<Token> {
        self.token.clone()
    }

    pub fn adopt(&mut self, stored: Option<Token>, now: SystemTime) {
        self.needs_reload = false;
        // An unchanged store may still contain a spent refresh token after a failed save.
        // Keep the token in memory in that case. A newly empty store means a sign-out.
        if same_record(&stored, &self.stored) {
            return;
        }

        self.stored.clone_from(&stored);
        // A save may have succeeded despite reporting an error. Keep the original renewal time.
        if same_record(&stored, &self.token) {
            return;
        }

        let previous = self.token.take();
        self.set(stored, now);
        // A different refresh token or expiry does not undo a refusal of the same access token.
        if let (Some(token), Some(old)) = (&mut self.token, previous)
            && token.has_same_access(&old)
        {
            token.refused = old.refused;
        }
    }

    pub fn begin_replacing(&mut self) {
        self.needs_reload = true;
        self.failure = None;
    }

    // Starts over with the result of a sign-in or a sign-out, which the store has too.
    pub fn replace(&mut self, mut token: Option<Token>, now: SystemTime) {
        // The application may have changed a clone of a token that was refused.
        if let Some(token) = &mut token {
            token.refused = Default::default();
        }

        *self = Self::default();
        self.set(token, now);
        self.saved();
    }

    // Takes a token that was just issued.
    pub fn accept(&mut self, mut token: Token, now: SystemTime) -> Token {
        if token.expires_at.is_some_and(|at| at <= now) {
            tracing::warn!("a new token looks expired, so it is used until the API refuses it");
            token.expires_at = None;
        }

        // The function may have changed a clone of the previous token.
        token.refused = Default::default();
        self.set(Some(token.clone()), now);

        token
    }

    pub fn saved(&mut self) {
        self.stored.clone_from(&self.token);
    }

    pub fn fail(&mut self, failure: Failure, until: Option<Instant>) {
        // A refused refresh token is not sent again.
        if let (Failure::SignInRequired(_), Some(token)) = (&failure, &mut self.token) {
            token.refresh_token = None;
        }

        self.failure = until.map(|until| (until, failure));
    }

    fn set(&mut self, token: Option<Token>, now: SystemTime) {
        // A token that lives for less than twice as long is renewed halfway through its life.
        let expires_at = token.as_ref().and_then(|token| token.expires_at);
        self.renew_at = expires_at.map(|at| {
            let left = at.duration_since(now).unwrap_or_default();

            at - EARLY.min(left / 2)
        });
        self.token = token;
        self.failure = None;
    }
}

fn same_record(a: &Option<Token>, b: &Option<Token>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.has_same_record(b),
        (None, None) => true,
        _ => false,
    }
}
