use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf, absolute},
};

use winapi_util::file::information;
use windows_sys::Win32::{
    Foundation::ERROR_ALREADY_EXISTS,
    Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL, WRITE_DAC,
        WRITE_OWNER,
    },
};

use super::{open_after_rename::open_after_rename, reject_reparse, security, validate_path};
use crate::{
    platform::make_staged,
    refusal::{Refusal, refused_as},
};

#[derive(Debug)]
pub struct Directory {
    path: PathBuf,
    // Deny delete sharing so the immediate parent stays in place during publication.
    handle: File,
}

impl Directory {
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::open_with(path, 0)
    }

    // Opens a directory to keep using. The handle denies delete sharing, which also keeps every
    // real ancestor in place. A link among the ancestors could still be pointed elsewhere, so
    // later calls use the resolved path.
    pub fn open_held(path: &Path) -> io::Result<Self> {
        let named = Self::open(path)?;
        // Refuse a network or device path before resolving it.
        validate_path(&named.path)?;
        let resolved = Self::open(&fs::canonicalize(path)?)?;
        let (before, after) = (information(&named.handle)?, information(&resolved.handle)?);
        if before.volume_serial_number() != after.volume_serial_number()
            || before.file_index() != after.file_index()
        {
            return Err(refused_as(
                ErrorKind::Other,
                Refusal::Changed,
                "directory changed while it was opened",
            ));
        }

        Ok(resolved)
    }

    // Holds the directory `name` of this held one. The path of this one has no link in it and
    // still leads to it, so the path of the child does too.
    pub fn open_held_child(&self, name: &OsStr) -> io::Result<Self> {
        Self::open(&self.path.join(name))
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            path: self.path.clone(),
            handle: self.handle.try_clone()?,
        })
    }

    fn open_with(path: &Path, extra_access: u32) -> io::Result<Self> {
        let path = absolute(path)?;
        let mut options = OpenOptions::new();
        options
            .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | extra_access)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
        let handle = open_after_rename(|| options.open(&path))?;

        let metadata = handle.metadata()?;
        reject_reparse(&metadata)?;
        if !metadata.is_dir() {
            return Err(ErrorKind::NotADirectory.into());
        }

        Ok(Self { path, handle })
    }

    // Creates the private directory under a temporary name and gives it `name` once it is private.
    // Another call can make a directory in one that it finds under its final name, and the inner
    // one can then be left with another owner once the outer DACL is set. A directory created
    // by an elevated process can belong to the Administrators group until its owner is set.
    pub fn create_private_dir(&self, name: &OsStr) -> io::Result<()> {
        // A taken name is reported before anything is made.
        match fs::symlink_metadata(self.path.join(name)) {
            Ok(_) => return Err(io::Error::from_raw_os_error(ERROR_ALREADY_EXISTS as i32)),
            Err(error) if error.kind() == ErrorKind::NotFound => {},
            Err(error) => return Err(error),
        }

        // Only an empty directory can be removed, so what was put into one stays.
        let discard = |temporary: &OsStr| {
            let _ = fs::remove_dir(self.path.join(temporary));
        };

        let (temporary, ()) = make_staged(self.name_base(), |temporary| {
            self.create_private_dir_in_place(temporary)
                .inspect_err(|error| {
                    if error.kind() != ErrorKind::AlreadyExists {
                        discard(temporary);
                    }
                })
        })?;

        self.rename_new(&temporary, name)
            .inspect_err(|_| discard(&temporary))
    }

    // Makes the directory under `name` and then makes it private there.
    fn create_private_dir_in_place(&self, name: &OsStr) -> io::Result<()> {
        let path = self.path.join(name);
        fs::create_dir(&path)?;
        let mut dir = Self::open_with(&path, READ_CONTROL | WRITE_DAC | WRITE_OWNER)?;

        security::make_private_dir(&mut dir.handle)
    }

    // A held directory cannot be deleted or moved, so only its permissions can change.
    pub fn check_held(&self) -> io::Result<()> {
        self.check_private_dir()
    }

    // The handle denies delete sharing, so the directory stays while it is open.
    #[expect(clippy::unused_self, reason = "the Unix version reads the directory")]
    pub fn is_deleted(&self) -> bool {
        false
    }

    // A held directory cannot be deleted, so the check needs no listing.
    pub fn check_held_by_listing(&self) -> io::Result<()> {
        self.check_held()
    }

    pub fn check_private_dir(&self) -> io::Result<()> {
        validate_path(&self.path)?;
        let dir = Self::open_with(&self.path, READ_CONTROL)?;

        security::check_private_dir(&dir.handle)
    }

    pub fn name_base(&self) -> &Path {
        &self.path
    }

    pub fn sync(&self) -> io::Result<()> {
        // File data was flushed before publication. No directory flush is promised on Windows.
        Ok(())
    }
}
