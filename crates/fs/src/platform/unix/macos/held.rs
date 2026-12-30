use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, ErrorKind},
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

use rustix::fs::getpath;

use crate::refusal::{Refusal, refused_as};

// How many times to ask for the path of an open file or directory before giving up.
const HELD_ATTEMPTS: usize = 16;

// Runs `work` on the current path of `handle` or its entry `name`. A rename can make that
// path stale, so ask the kernel again on failure.
pub fn at_held_path<T>(
    handle: &File,
    name: Option<&OsStr>,
    mut work: impl FnMut(&Path) -> io::Result<T>,
) -> io::Result<T> {
    let mut attempt = || work(&held_path(handle, name)?);

    let mut result = attempt();
    for _ in 1..HELD_ATTEMPTS {
        if result.is_ok() {
            break;
        }

        result = attempt();
    }

    result.map_err(|error| {
        if error.kind() != ErrorKind::NotFound {
            return error;
        }

        let what = if name.is_some() {
            "private file"
        } else if handle.metadata().is_ok_and(|metadata| metadata.is_dir()) {
            "private directory"
        } else {
            "file"
        };

        refused_as(
            ErrorKind::Other,
            Refusal::Changed,
            format!("could not find the open {what} to change its ACL"),
        )
    })
}

// Returns the path the kernel reports now for `handle` or its entry `name`.
fn held_path(handle: &File, name: Option<&OsStr>) -> io::Result<PathBuf> {
    let mut path = PathBuf::from(OsString::from_vec(getpath(handle)?.into_bytes()));
    if let Some(name) = name {
        path.push(name);
    }

    Ok(path)
}

#[cfg(test)]
mod tests;
