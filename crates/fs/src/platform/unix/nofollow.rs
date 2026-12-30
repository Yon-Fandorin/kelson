//! Opens one directory component at a time, starting at the root or an open directory.

use std::{
    ffi::OsStr,
    fs::File,
    io::{self, ErrorKind},
    os::fd::{AsFd, BorrowedFd},
    path::{Component, Path},
};

use rustix::{
    fs::{AtFlags, CWD, FileType, Mode, OFlags, openat, statat},
    io::Errno,
};

use crate::refusal::{Refusal, refused_as};

/// Opens an absolute directory path for listing without following any symbolic links.
///
/// Available on Unix only. On macOS, `/tmp` and `/var` are symlinks. Use `/private/tmp`
/// and `/private/var` to reach those directories directly. A `..` component opens the
/// parent of the directory reached so far.
///
/// On Linux and macOS only the last directory needs list permission. This call does
/// not check ownership or permissions for privacy. Keep the ancestors stable if a
/// concurrent rename could move an opened directory outside the intended tree.
///
/// # Errors
///
/// Returns [`Refusal::InvalidName`] for a relative path and [`Refusal::Symlink`] for a
/// symbolic link, both with [`ErrorKind::InvalidInput`]. Otherwise returns the system error
/// if a directory cannot be opened.
pub fn open_dir_nofollow(path: impl AsRef<Path>) -> io::Result<File> {
    let path = path.as_ref();
    if !path.is_absolute() {
        return Err(refused_as(
            ErrorKind::InvalidInput,
            Refusal::InvalidName,
            "expected an absolute directory path",
        ));
    }

    walk(CWD, path)
}

/// Opens a directory relative to `dir` without following any symbolic links.
///
/// Available on Unix only. An empty path or `.` reopens `dir` with an independent
/// read position. The same permissions and rename precautions as for [`open_dir_nofollow`]
/// apply.
///
/// # Errors
///
/// Returns [`ErrorKind::InvalidInput`] with [`Refusal::InvalidName`] for an absolute path
/// or any `..` component. Otherwise fails as [`open_dir_nofollow`] does.
pub fn open_dir_nofollow_at(dir: &File, relative: impl AsRef<Path>) -> io::Result<File> {
    let path = relative.as_ref();
    if path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return Err(refused_as(
            ErrorKind::InvalidInput,
            Refusal::InvalidName,
            "expected a relative directory path without '..'",
        ));
    }

    walk(dir.as_fd(), path)
}

fn walk(start: BorrowedFd<'_>, path: &Path) -> io::Result<File> {
    #[cfg(target_os = "linux")]
    let search = OFlags::PATH;
    #[cfg(target_os = "macos")]
    let search = OFlags::from_bits_retain(libc::O_SEARCH as u32);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let search = OFlags::RDONLY;

    let mut parts = path.components();
    let last = parts.next_back().unwrap_or(Component::CurDir);
    let mut parent = None;
    for part in parts {
        let base = parent.as_ref().map_or(start, AsFd::as_fd);
        parent = Some(open_component(base, part.as_os_str(), search)?);
    }

    let base = parent.as_ref().map_or(start, AsFd::as_fd);
    open_component(base, last.as_os_str(), OFlags::RDONLY)
}

fn open_component(dir: BorrowedFd<'_>, name: &OsStr, access: OFlags) -> io::Result<File> {
    let flags = access | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    openat(dir, name, flags, Mode::empty())
        .map(File::from)
        .map_err(|error| {
            // Linux also reports ENOTDIR for a symlink. This second lookup only classifies
            // a failed open, so a concurrent rename can affect the diagnosis.
            if error == Errno::LOOP
                || error == Errno::NOTDIR
                    && statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)
                        .is_ok_and(|stat| FileType::from_raw_mode(stat.st_mode).is_symlink())
            {
                return refused_as(
                    ErrorKind::InvalidInput,
                    Refusal::Symlink,
                    "directory path contains a symbolic link",
                );
            }

            error.into()
        })
}
