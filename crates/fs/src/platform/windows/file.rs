use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::{FileTypeExt, OpenOptionsExt},
};

use windows_sys::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE},
    Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE, WRITE_DAC, WRITE_OWNER,
    },
};

use super::{Directory, open_after_rename::open_after_rename};
use crate::platform::Access;

impl Directory {
    pub fn open_file(&self, name: &OsStr, access: Access) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let path = self.name_base().join(name);

        match access {
            Access::Read => options.open(path),
            Access::SharedLock | Access::ExclusiveLock => {
                options
                    .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                    .write(matches!(access, Access::ExclusiveLock));

                open_after_rename(|| options.open(&path))
            },
            // An append handle shares deletion so the file can be renamed while it is open.
            // It can only write at the end of the file.
            Access::Append => options.append(true).open(path),
        }
    }

    pub fn create(&self, name: &OsStr) -> io::Result<File> {
        // No other data handle may open the file before the DACL has been verified.
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .access_mode(GENERIC_READ | GENERIC_WRITE | WRITE_DAC | WRITE_OWNER)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.name_base().join(name))
    }

    pub fn create_document(&self, name: &OsStr) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .access_mode(GENERIC_WRITE | WRITE_OWNER)
            .share_mode(0)
            .open(self.name_base().join(name))
    }

    pub fn remove(&self, name: &OsStr) -> io::Result<()> {
        fs::remove_file(self.name_base().join(name))
    }

    // Removes the entry `name`, which is a file, a link or an empty directory. A link is not
    // followed.
    pub fn remove_entry(&self, name: &OsStr) -> io::Result<()> {
        let path = self.name_base().join(name);
        let kind = fs::symlink_metadata(&path)?.file_type();
        // A junction or a link to a directory is removed as a directory, which leaves its target.
        if kind.is_dir() || kind.is_symlink_dir() {
            fs::remove_dir(path)
        } else {
            fs::remove_file(path)
        }
    }
}
