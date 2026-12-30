//! Parses log level directives and reports the position of an invalid directive.

use tracing_subscriber::filter::{LevelFilter, Targets};

use crate::Error;

pub fn parse_filter(input: &str) -> Result<Targets, Error> {
    let mut filter = Targets::new();
    for (index, directive) in input.split(',').enumerate() {
        filter = add_directive(filter, directive).ok_or(Error::InvalidLevel {
            directive: index + 1,
        })?;
    }

    Ok(filter)
}

fn add_directive(filter: Targets, directive: &str) -> Option<Targets> {
    let (target, level) = match directive.split_once('=') {
        Some((target, level)) => (Some(target.trim()), level.trim()),
        None => (None, directive.trim()),
    };

    // LevelFilter also accepts empty and numeric values.
    if level.is_empty() || !level.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }

    let level = level.parse::<LevelFilter>().ok()?;

    match target {
        Some(prefix) if valid_target(prefix) => Some(filter.with_target(prefix, level)),
        Some(_) => None,
        None => Some(filter.with_default(level)),
    }
}

fn valid_target(target: &str) -> bool {
    !target.is_empty()
        && target
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}
