use std::{
    ffi::OsStr,
    fs::{File, Metadata},
    io::{self, ErrorKind},
    os::unix::fs::MetadataExt,
};

use rustix::fs::{AtFlags, Dir, statat};

use super::Directory;
use crate::refusal::{Refusal, refused_as};

pub fn file_id(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

impl Directory {
    // Waits for a rename that is changing the directory. Linux holds the directory's lock for a
    // whole rename and takes it to list entries, so reading one entry is enough there.
    pub fn wait_for_rename(&self) {
        let _ = Dir::read_from(self.as_fd()).map(|mut entries| entries.next());
    }

    // Returns the device and inode of the entry `name`, without following a symlink there.
    pub fn entry_id(&self, name: &OsStr) -> io::Result<(u64, u64)> {
        let entry = statat(self.as_fd(), name, AtFlags::SYMLINK_NOFOLLOW)?;
        #[cfg(target_os = "macos")]
        let device = entry.st_dev as u64;
        #[cfg(not(target_os = "macos"))]
        let device = entry.st_dev;

        Ok((device, entry.st_ino))
    }

    pub fn check_lock(&self, name: &OsStr, file: &File) -> io::Result<()> {
        let locked = file.metadata()?;
        if self.entry_id(name)? != file_id(&locked) {
            return Err(refused_as(
                ErrorKind::Other,
                Refusal::Changed,
                "lock file changed during acquisition",
            ));
        }

        Ok(())
    }
}
