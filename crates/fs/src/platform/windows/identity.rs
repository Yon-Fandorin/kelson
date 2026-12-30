use std::{ffi::OsStr, fs::File, io};

use winapi_util::file::{Information, information};

use super::Directory;
use crate::platform::Access;

pub fn file_id(info: &Information) -> (u64, u64) {
    (info.volume_serial_number(), info.file_index())
}

impl Directory {
    // A rename changes nothing that is checked here before the name moves.
    pub fn wait_for_rename(&self) {}

    // Returns the volume and file index of the entry `name`, without following a reparse point
    // there.
    pub fn entry_id(&self, name: &OsStr) -> io::Result<(u64, u64)> {
        let info = information(self.open_file(name, Access::Read)?)?;

        Ok(file_id(&info))
    }

    pub fn check_lock(&self, _name: &OsStr, _file: &File) -> io::Result<()> {
        // Handles opened for locking deny delete sharing, so the name cannot move to another file.
        Ok(())
    }
}
