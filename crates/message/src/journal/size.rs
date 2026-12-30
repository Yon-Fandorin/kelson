//! Counts bytes and enforces the journal batch and payload limits.

use crate::{Error, Kind, MAX_PAYLOAD, Result, store::Entry};

pub const MAX_BYTES: usize = 8 * 1024 * 1024;

pub fn bytes(messages: &[Entry]) -> usize {
    messages
        .iter()
        .map(|m| {
            m.body.len()
                + m.meta.source.len()
                + m.meta.topic.len()
                + m.meta.key.as_ref().map_or(0, String::len)
        })
        .sum()
}

pub fn validate(messages: &[Entry]) -> Result<()> {
    if bytes(messages) > MAX_BYTES || messages.iter().any(|m| m.body.len() > MAX_PAYLOAD) {
        return Err(Error::from_kind(Kind::InvalidArgument).context(
            "journal batch exceeds 8 MiB or a body exceeds 1 MiB, \
             split the batch or reduce the payload",
        ));
    }

    Ok(())
}
