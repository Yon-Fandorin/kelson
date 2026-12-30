//! Keyed admission of one command.

use std::num::NonZeroU64;

use super::{SendOptions, scope::Output, state::Dispatch};
use crate::{
    Command, Error, Kind, Result, Submitted,
    store::{Accepted, SubmissionKey},
};

const MAX_KEY_LEN: usize = 255;
const MAX_FINGERPRINT_LEN: usize = 64;

/// The journal key and optional restrictions for one command.
/// Use `Submission::new("report", month.to_string())` for one report per month.
#[derive(Clone, Debug)]
#[must_use]
pub struct Submission {
    key: SubmissionKey,
    options: SendOptions,
    limit: Option<NonZeroU64>,
}

impl Submission {
    /// Creates a scoped key, for example `Submission::new("mail", "welcome-42")`.
    /// Both strings take 1 to 255 bytes.
    pub fn new(scope: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            key: SubmissionKey {
                scope: scope.into(),
                key: key.into(),
                fingerprint: None,
            },
            options: SendOptions::new(),
            limit: None,
        }
    }

    /// Requires a matching fingerprint of 1 to 64 bytes, as in `sub.fingerprint(vec![1])`.
    pub fn fingerprint(mut self, bytes: Vec<u8>) -> Self {
        self.key.fingerprint = Some(bytes);

        self
    }

    /// Sets a schedule for a new command with `sub.options(options)`.
    pub fn options(mut self, options: SendOptions) -> Self {
        self.options = options;

        self
    }

    /// Limits outstanding journal commands, as in `sub.if_below(max)`.
    /// An existing key still returns its original ID at capacity.
    pub fn if_below(mut self, max: NonZeroU64) -> Self {
        self.limit = Some(max);

        self
    }
}

impl Dispatch {
    pub async fn submit_once<C: Command>(&self, command: C, sub: Submission) -> Result<Submitted> {
        if !self.has_journal() {
            return Err(Error::from_kind(Kind::FailedPrecondition)
                .context("attach a journal before calling submit_once"));
        }

        let permit = self.admit()?;
        let key = sub.key;
        key.validate()?;

        let message = self.encode(command, None, sub.options)?;
        let output = Output {
            staged: vec![message],
            ..Output::default()
        };

        match self
            .commit(output, sub.limit, Some(key), permit, None)
            .await?
        {
            Accepted::Inserted(items) => items
                .first()
                .map(|row| Submitted::Inserted(row.id))
                .ok_or_else(|| Error::msg("missing command receipt")),
            #[cfg(any(feature = "sqlite", feature = "postgres"))]
            Accepted::Existing(id) => Ok(Submitted::Existing(id)),
        }
    }
}

impl SubmissionKey {
    pub fn validate(&self) -> Result<()> {
        if !(1..=MAX_KEY_LEN).contains(&self.scope.len())
            || !(1..=MAX_KEY_LEN).contains(&self.key.len())
            || self
                .fingerprint
                .as_ref()
                .is_some_and(|v| !(1..=MAX_FINGERPRINT_LEN).contains(&v.len()))
        {
            return Err(Error::from_kind(Kind::InvalidArgument).context("invalid submission key"));
        }

        Ok(())
    }
}
