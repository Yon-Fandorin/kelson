//! Checks journal names and messages before PostgreSQL lookup or registration.

use crate::{Error, Kind, Result, journal::validate, store::Entry};

const MAX_KEY: usize = 2048;

const MAX_NAME: usize = 1024;

pub fn name(value: &str) -> Result<()> {
    if value.len() > MAX_NAME || value.contains('\0') {
        return Err(Error::from_kind(Kind::InvalidArgument).context(format!(
            "journal names must fit in {MAX_NAME} bytes and contain no NUL"
        )));
    }

    Ok(())
}

pub fn messages(messages: &[Entry]) -> Result<()> {
    validate(messages)?;
    for m in messages {
        name(m.meta.topic)?;
        if let Some(group) = &m.target {
            name(group)?;
        }

        if m.meta.key.as_ref().is_some_and(|k| k.len() > MAX_KEY) || m.meta.source.contains('\0') {
            return Err(
                Error::from_kind(Kind::InvalidArgument).context("invalid journal key or source")
            );
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests;
