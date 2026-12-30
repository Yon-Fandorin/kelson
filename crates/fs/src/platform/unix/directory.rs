//! Holds an open directory and accesses its ACL and those of its entries.

use std::{
    ffi::OsStr,
    fs::{File, Metadata, Permissions},
    io,
    os::fd::{AsFd, BorrowedFd},
    path::Path,
};
#[cfg(target_os = "macos")]
use std::{fs, path::PathBuf};

#[cfg(target_os = "macos")]
use exacl::AclEntry;
use rustix::fs::{Mode, OFlags, open, openat};

#[cfg(target_os = "macos")]
use super::macos;

// The flags that open a directory without following a symlink there.
const UNFOLLOWED_DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

#[derive(Debug)]
pub struct Directory {
    file: File,
    // The path to change ACLs by, or `None` for a held directory, which may have moved since it
    // was opened.
    #[cfg(target_os = "macos")]
    path: Option<PathBuf>,
}

impl Directory {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = open(path, UNFOLLOWED_DIRECTORY, Mode::empty())?.into();

        Ok(Self {
            file,
            #[cfg(target_os = "macos")]
            path: Some(path.to_owned()),
        })
    }

    // Opens a directory to keep using after its path changes.
    pub fn open_held(path: &Path) -> io::Result<Self> {
        Self::open(path).map(|directory| Self::held(directory.file))
    }

    // Holds the directory behind a caller's descriptor. It is opened again because that descriptor
    // can lack read access, as with `O_PATH`, and `fsync` needs it. This also rejects other file
    // types.
    pub fn reopen(fd: BorrowedFd<'_>) -> io::Result<Self> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;

        Ok(Self::held(openat(fd, ".", flags, Mode::empty())?.into()))
    }

    fn held(file: File) -> Self {
        Self {
            file,
            #[cfg(target_os = "macos")]
            path: None,
        }
    }

    // Opens the directory `name` of this one, without following a symlink there. Unlike
    // `open_held_child`, it passes on the path to change ACLs by, if this one has it.
    pub fn open_child(&self, name: &OsStr) -> io::Result<Self> {
        let file = openat(&self.file, name, UNFOLLOWED_DIRECTORY, Mode::empty())?.into();

        Ok(Self {
            file,
            #[cfg(target_os = "macos")]
            path: self.path.as_ref().map(|path| path.join(name)),
        })
    }

    // Opens the directory `name` of this one to keep using after its path changes.
    pub fn open_held_child(&self, name: &OsStr) -> io::Result<Self> {
        self.open_child(name)
            .map(|directory| Self::held(directory.file))
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            file: self.file.try_clone()?,
            #[cfg(target_os = "macos")]
            path: self.path.clone(),
        })
    }

    pub fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }

    pub fn metadata(&self) -> io::Result<Metadata> {
        self.file.metadata()
    }

    pub fn set_permissions(&self, permissions: Permissions) -> io::Result<()> {
        self.file.set_permissions(permissions)
    }

    pub fn name_base(&self) -> &Path {
        // Only the generated basename is used by openat. Avoid resolving the process cwd.
        Path::new("/")
    }

    pub fn sync(&self) -> io::Result<()> {
        self.file.sync_all()
    }

    // Returns the entries of the ACL of `opened`, which is the directory itself or its entry
    // `name`.
    #[cfg(target_os = "macos")]
    pub fn read_acl(&self, name: Option<&OsStr>, opened: &Metadata) -> io::Result<Vec<AclEntry>> {
        self.at_acl_path(name, |path| macos::read_acl(path, opened))
    }

    // Makes `entries` the whole ACL of `opened`, which is the entry `name`.
    #[cfg(target_os = "macos")]
    pub fn write_acl(
        &self,
        name: &OsStr,
        opened: &Metadata,
        entries: &[AclEntry],
    ) -> io::Result<()> {
        self.at_acl_path(Some(name), |path| macos::write_acl(path, opened, entries))
    }

    // Removes the temporary file `name` after lifting what its ACL denies about deleting it. A new
    // file got such an entry from its directory, and a replacement from its document. Only this
    // call knows the random name, so the path leads to that file.
    #[cfg(target_os = "macos")]
    pub fn remove_despite_acl(&self, name: &OsStr) -> io::Result<()> {
        self.at_acl_path(Some(name), |path| {
            macos::lift_delete_denials(path, &fs::symlink_metadata(path)?)
        })?;

        self.remove(name)
    }

    // Takes the entries that allow access from `created`, which this call made and is the
    // directory itself or its entry `name`.
    #[cfg(target_os = "macos")]
    pub fn keep_private(&self, name: Option<&OsStr>, created: &Metadata) -> io::Result<()> {
        self.at_acl_path(name, |path| macos::keep_private(path, created))
    }

    // Runs `work` on a path of the directory itself or of its entry `name`, because the ACL library
    // takes a path.
    #[cfg(target_os = "macos")]
    fn at_acl_path<T>(
        &self,
        name: Option<&OsStr>,
        mut work: impl FnMut(&Path) -> io::Result<T>,
    ) -> io::Result<T> {
        match (&self.path, name) {
            (Some(path), Some(name)) => work(&path.join(name)),
            (Some(path), None) => work(path),
            (None, name) => macos::at_held_path(&self.file, name, work),
        }
    }
}
