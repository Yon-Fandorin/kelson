//! An access token and the form in which it is saved.

pub mod source;
pub mod store;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;
use serde_json::json;

use crate::{Error, SecretString, error::SourceError};

/// Access token and what is needed to renew it.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Token {
    /// Value sent with each request.
    pub access_token: SecretString,
    /// Value that gets the next token, if the server issued one.
    pub refresh_token: Option<SecretString>,
    /// Time from which the token no longer works.
    ///
    /// Without it, the source uses the token until the API answers 401 or you call
    /// [`reject`](Self::reject).
    pub expires_at: Option<SystemTime>,
    // Clones share it, so a refusal reaches the source even if a later token has the same text.
    refused: Arc<AtomicBool>,
}

impl Token {
    /// Creates a token that has no refresh token and no known expiry.
    #[must_use]
    pub fn new(access_token: SecretString) -> Self {
        Self {
            access_token,
            refresh_token: None,
            expires_at: None,
            refused: Arc::default(),
        }
    }

    /// Tells the source of this token that a server refused it.
    ///
    /// An [`HttpClient`](crate::HttpClient) does this on the first 401 from the request's
    /// original origin. Call it for a token from [`TokenSource::token`](crate::TokenSource::token)
    /// that you sent in another way,
    /// such as in the first message of a WebSocket. Rejection applies to all clones of this token.
    /// A later token with the same value remains valid. The next request triggers renewal.
    pub fn reject(&self) {
        self.refused.store(true, Ordering::Relaxed);
    }

    /// Returns the token as JSON in plaintext, for a [`TokenStore`](crate::TokenStore).
    ///
    /// The fields are `access_token`, `refresh_token` and `expires_at`. The last one is in whole
    /// seconds since the Unix epoch, rounded down. The last two fields can be `null`.
    #[must_use]
    pub fn expose_json(&self) -> String {
        json!({
            "access_token": self.access_token.expose_secret(),
            "refresh_token": self.refresh_value(),
            "expires_at": self.expiry_seconds(),
        })
        .to_string()
    }

    /// Reads what [`expose_json`](Self::expose_json) wrote.
    ///
    /// Missing `refresh_token` and `expires_at` fields count as `null`. Unknown fields are
    /// discarded.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Token`] for malformed data, empty tokens or an expiry outside the
    /// range of [`SystemTime`]. The error does not quote the input.
    pub fn from_json(json: &str) -> Result<Self, Error> {
        Self::read(json).ok_or_else(|| SourceError::Unreadable.into())
    }

    fn read(json: &str) -> Option<Self> {
        let saved: Saved = serde_json::from_str(json).ok()?;
        let mut token = Self::new(saved.access_token.try_into().ok()?);
        if let Some(refresh_token) = saved.refresh_token {
            token.refresh_token = Some(refresh_token.try_into().ok()?);
        }

        if let Some(seconds) = saved.expires_at {
            token.expires_at = Some(UNIX_EPOCH.checked_add(Duration::from_secs(seconds))?);
        }

        Some(token)
    }

    pub(crate) fn is_refused(&self) -> bool {
        self.refused.load(Ordering::Relaxed)
    }

    // Compare all three fields at the precision of the saved JSON.
    fn has_same_record(&self, other: &Self) -> bool {
        self.has_same_access(other)
            && self.refresh_value() == other.refresh_value()
            && self.expiry_seconds() == other.expiry_seconds()
    }

    fn has_same_access(&self, other: &Self) -> bool {
        self.access_token.expose_secret() == other.access_token.expose_secret()
    }

    fn refresh_value(&self) -> Option<&str> {
        self.refresh_token.as_ref().map(SecretString::expose_secret)
    }

    fn expiry_seconds(&self) -> Option<u64> {
        let since_epoch = self.expires_at?.duration_since(UNIX_EPOCH);

        Some(since_epoch.unwrap_or_default().as_secs())
    }
}

#[derive(Deserialize)]
struct Saved {
    access_token: String,
    refresh_token: Option<String>,
    expires_at: Option<u64>,
}
