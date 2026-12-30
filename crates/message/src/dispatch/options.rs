//! Resolves a command's schedule once, when it enters the outbox.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{Clock, Error, Kind, Result, policy::MAX_DELAY, store::ReadyAt};

/// A command's visibility and exclusive expiry times.
/// Combine them with `SendOptions::new().after(delay).expires_after(ttl)`.
///
/// The dispatcher rejects times before the Unix epoch or more than 36,500 days after
/// message creation. If you set both times, the expiry must follow the scheduled time.
#[derive(Clone, Copy, Debug, Default)]
#[must_use]
pub struct SendOptions {
    visible: Option<Moment>,
    expires: Option<Moment>,
}

impl SendOptions {
    /// Creates an immediate command with no deadline, like `SendOptions::default()`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the schedule with a wall time, as in `options.at(midnight)`.
    pub fn at(mut self, time: SystemTime) -> Self {
        self.visible = Some(Moment::Absolute(time));

        self
    }

    /// Counts from creation, as in `options.after(Duration::from_secs(30))`.
    pub fn after(mut self, delay: Duration) -> Self {
        self.visible = Some(Moment::Relative(delay));

        self
    }

    /// Sets the deadline for every attempt, as in `options.expires_at(midnight)`.
    pub fn expires_at(mut self, time: SystemTime) -> Self {
        self.expires = Some(Moment::Absolute(time));

        self
    }

    /// Counts the lifetime from creation, as in `options.expires_after(Duration::from_hours(1))`.
    pub fn expires_after(mut self, ttl: Duration) -> Self {
        self.expires = Some(Moment::Relative(ttl));

        self
    }
}

#[derive(Clone, Copy, Debug)]
enum Moment {
    Absolute(SystemTime),
    Relative(Duration),
}

pub fn resolve(
    options: SendOptions,
    now: SystemTime,
    clock: &dyn Clock,
) -> Result<(Option<ReadyAt>, Option<SystemTime>)> {
    let invalid =
        || Error::from_kind(Kind::InvalidArgument).context("invalid command schedule or deadline");
    let at = |moment| {
        let time = match moment {
            Moment::Absolute(time) => time,
            Moment::Relative(wait) => now.checked_add(wait).ok_or_else(invalid)?,
        };

        if time < UNIX_EPOCH || time.duration_since(now).unwrap_or_default() > MAX_DELAY {
            return Err(invalid());
        }

        Ok(time)
    };

    let visible = options.visible.map(at).transpose()?;
    let expires_at = options.expires.map(at).transpose()?;

    if let Some(wall) = visible {
        if expires_at.is_some_and(|end| end <= wall) {
            return Err(invalid());
        }

        let due = clock
            .now()
            .checked_add(wall.duration_since(now).unwrap_or_default())
            .ok_or_else(invalid)?;

        return Ok((
            Some(ReadyAt {
                wall,
                monotonic: Some(due),
            }),
            expires_at,
        ));
    }

    Ok((None, expires_at))
}
