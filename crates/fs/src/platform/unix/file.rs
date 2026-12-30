use std::{ffi::OsStr, fs::File, io};

use rustix::fs::{AtFlags, FileType, Mode, OFlags, openat, statat, unlinkat};

use super::Directory;
use crate::platform::Access;

impl Directory {
    pub fn open_file(&self, name: &OsStr, access: Access) -> io::Result<File> {
        let access_flags = match access {
            Access::Read | Access::SharedLock => OFlags::RDONLY,
            Access::ExclusiveLock => OFlags::RDWR,
            Access::Append => OFlags::RDWR | OFlags::APPEND,
        };

        let flags =
            access_flags | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;

        Ok(openat(self.as_fd(), name, flags, Mode::empty())?.into())
    }

    pub fn create(&self, name: &OsStr) -> io::Result<File> {
        self.create_with_mode(name, Mode::RUSR | Mode::WUSR)
    }

    pub fn create_document(&self, name: &OsStr) -> io::Result<File> {
        // Let the system apply the umask or default ACL at creation.
        self.create_with_mode(name, Mode::from_raw_mode(0o666))
    }

    fn create_with_mode(&self, name: &OsStr, mode: Mode) -> io::Result<File> {
        let flags =
            OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW;

        Ok(openat(self.as_fd(), name, flags, mode)?.into())
    }

    pub fn remove(&self, name: &OsStr) -> io::Result<()> {
        Ok(unlinkat(self.as_fd(), name, AtFlags::empty())?)
    }

    // Removes the entry `name`, which is a file, a link or an empty directory. A link is not
    // followed.
    pub fn remove_entry(&self, name: &OsStr) -> io::Result<()> {
        let entry = statat(self.as_fd(), name, AtFlags::SYMLINK_NOFOLLOW)?;
        let flags = if FileType::from_raw_mode(entry.st_mode).is_dir() {
            AtFlags::REMOVEDIR
        } else {
            AtFlags::empty()
        };

        Ok(unlinkat(self.as_fd(), name, flags)?)
    }
}
