use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, ErrorKind},
    os::windows::ffi::OsStrExt,
    path::{Component, PathBuf, Prefix},
};

use tempfile::TempPath;
use windows_sys::Win32::Foundation::MAX_PATH;

use super::Directory;

impl Directory {
    pub fn replace(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        fs::rename(self.name_base().join(from), self.name_base().join(to))
    }

    // Returns whether `from` stays as a second name, which a move does not leave.
    pub fn install_new(&self, from: &OsStr, to: &OsStr) -> io::Result<bool> {
        // Another process can immediately lock the new file without delete sharing.
        // A move avoids having to unlink a second name for that same file afterwards.
        let mut temporary = TempPath::try_from_path(self.move_path(from))?;
        temporary.disable_cleanup(true);

        temporary
            .persist_noclobber(self.move_path(to))
            .map_err(|error| error.error)?;

        Ok(false)
    }

    // Moves `from` to `to`, which fails with `AlreadyExists` if `to` is taken.
    pub fn rename_new(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let (source, destination) = (self.name_base().join(from), self.name_base().join(to));
        let attributes = fs::symlink_metadata(&source)?.permissions();
        // Windows takes a move of a name to itself as done.
        if from == to {
            return Err(ErrorKind::AlreadyExists.into());
        }

        // `install_new` clears the attributes of the source before the move, and marks the source
        // temporary if the move fails, so put them back.
        let moved = self.install_new(from, to).map(drop);
        let _ = fs::set_permissions(if moved.is_ok() { destination } else { source }, attributes);

        moved
    }

    fn move_path(&self, name: &OsStr) -> PathBuf {
        // tempfile passes both paths directly to Win32. Only extend normalized,
        // absolute drive paths that would exceed the limit including the terminator.
        let path = self.name_base().join(name);
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return path;
        };

        if matches!(prefix.kind(), Prefix::Disk(_))
            && path.as_os_str().encode_wide().count() >= MAX_PATH as usize
        {
            let mut extended = OsString::from(r"\\?\");
            extended.push(path);

            return PathBuf::from(extended);
        }

        path
    }
}
