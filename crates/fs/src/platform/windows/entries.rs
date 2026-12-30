use std::{
    ffi::OsString,
    fs::{self, ReadDir},
    io,
};

use super::Directory;

impl Directory {
    // Lists the names, from the first one on every call. The held handle keeps the path on this
    // directory.
    pub fn entries(&self) -> io::Result<Entries> {
        fs::read_dir(self.name_base()).map(Entries)
    }
}

// The names in a directory. The system leaves out "." and "..".
#[derive(Debug)]
pub struct Entries(ReadDir);

impl Iterator for Entries {
    type Item = io::Result<OsString>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0
            .next()
            .map(|entry| entry.map(|entry| entry.file_name()))
    }
}
