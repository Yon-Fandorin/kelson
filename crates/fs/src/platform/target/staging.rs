use std::{
    ffi::{OsStr, OsString},
    io::{self, ErrorKind},
    path::Path,
};

use tempfile::Builder;

use crate::refusal::{Refusal, refused_as};

// Prefix of the file names reserved for temporary files.
const STAGING_PREFIX: &str = "~";

// Suffix, compared without case, of the file names reserved for temporary files.
const STAGING_SUFFIX: &str = ".KFS";

/// Returns whether `name` is a file name this crate reserves for its temporary
/// files: one that starts with `~` and ends in `.KFS`, where the suffix is
/// ASCII case-insensitive.
///
/// Pass one file name, not a path: the whole argument is compared. A name
/// that is not reserved can still be an invalid path, and a write to it can
/// still fail.
///
/// # Examples
///
/// ```
/// use kelson_fs::is_reserved_name;
///
/// assert!(is_reserved_name("~state.kfs"));
/// assert!(!is_reserved_name("state.KFS"));
/// ```
pub fn is_reserved_name(name: impl AsRef<OsStr>) -> bool {
    let bytes = name.as_ref().as_encoded_bytes();
    let suffix = STAGING_SUFFIX.as_bytes();

    bytes.starts_with(STAGING_PREFIX.as_bytes())
        && bytes.len() >= suffix.len()
        && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

// Callers writing different destinations can hold different locks, so a destination must not name
// another call's temporary file.
pub fn reject_reserved(name: &OsStr) -> io::Result<()> {
    if is_reserved_name(name) {
        return Err(refused_as(
            ErrorKind::InvalidInput,
            Refusal::InvalidName,
            "file names matching ~*.KFS are reserved for temporary files",
        ));
    }

    Ok(())
}

// Makes an entry under a new temporary name in `base` and returns the name with what `make`
// returned. `make` creates the entry only if the name is free and otherwise fails with
// `AlreadyExists`, so that another name is tried. Removing the entry is up to the caller.
pub fn make_staged<T>(
    base: &Path,
    mut make: impl FnMut(&OsStr) -> io::Result<T>,
) -> io::Result<(OsString, T)> {
    // tempfile supplies random names and retries.
    let staged = Builder::new()
        .prefix(STAGING_PREFIX)
        .rand_bytes(7)
        .suffix(STAGING_SUFFIX)
        .disable_cleanup(true)
        .make_in(base, |candidate| {
            // Use uppercase 8.3 names to avoid a separate Windows short name.
            let name = candidate
                .file_name()
                .ok_or(ErrorKind::InvalidInput)?
                .to_ascii_uppercase();

            match make(&name) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(error),
                // tempfile puts `base` into the errors that it gets and drops their system code.
                made => Ok((name, made)),
            }
        })?;

    let (name, made) = staged.into_file();

    Ok((name, made?))
}
