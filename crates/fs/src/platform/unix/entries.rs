use std::{
    ffi::{OsStr, OsString},
    io, mem,
    os::unix::ffi::OsStrExt,
};

use rustix::fs::Dir;

use super::{
    Directory,
    deletion::{deleted_directory, read_detects_deletion},
};

impl Directory {
    // Lists the names, from the first one on every call.
    pub fn entries(&self) -> io::Result<Entries> {
        Ok(Entries {
            stream: Dir::read_from(self.as_fd())?,
            no_name_yet: true,
        })
    }
}

// The names in a directory, without "." and "..".
#[derive(Debug)]
pub struct Entries {
    stream: Dir,
    // Whether no name has been given yet. A deleted directory is empty, so only a listing without
    // names can hide a deletion.
    no_name_yet: bool,
}

impl Iterator for Entries {
    type Item = io::Result<OsString>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let Some(entry) = self.stream.next() else {
                let deleted = mem::take(&mut self.no_name_yet)
                    && self.stream.fd().is_ok_and(read_detects_deletion);

                return deleted.then(|| Err(deleted_directory()));
            };

            match entry {
                Ok(entry) => {
                    let name = entry.file_name().to_bytes();
                    if name != b"." && name != b".." {
                        self.no_name_yet = false;
                        return Some(Ok(OsStr::from_bytes(name).to_owned()));
                    }
                },
                Err(error) => {
                    self.no_name_yet = false;
                    return Some(Err(error.into()));
                },
            }
        }
    }
}
