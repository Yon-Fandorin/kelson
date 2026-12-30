use std::{
    ffi::OsStr,
    fs,
    io::{self, ErrorKind},
    path::Path,
};

use crate::platform::{Directory, Target, directory_itself, reject_reserved};

/// Creates a directory for a private file and its sidecars.
///
/// Use a trusted, stable parent. Unix requests mode `0700` and adds back the owner permissions that
/// the umask takes, but the call fails if the umask leaves a directory that cannot be opened. On
/// macOS the new directory loses the ACL entries that allow access which the parent passes on, and
/// Windows sets an owner-only inheritable DACL on it. Both do so under a temporary `~*.KFS` name
/// and rename the directory once it is private, so a process that dies during the call leaves only
/// that temporary directory.
///
/// macOS makes the directory under its final name instead where the file system cannot rename
/// without replacing, where an entry in the parent's ACL denies `delete_child`, or denies
/// `delete` and passes on to new directories, and where that ACL cannot be read.
///
/// This does not sync the parent directory, so a crash can undo the creation. On Unix, open
/// the parent with [`File::open`](std::fs::File::open) and call
/// [`sync_all`](std::fs::File::sync_all) if the new name must survive a crash.
///
/// # Errors
///
/// The path must end in an actual directory name. Returns
/// [`InvalidInput`](ErrorKind::InvalidInput) for reserved names such as `~x.KFS`,
/// trailing separators, and paths ending in `/.` or the Windows form `\.`.
///
/// Returns [`AlreadyExists`](ErrorKind::AlreadyExists) if the path exists, which
/// [`create_private_dir_all`] accepts for a directory, and fails if creation
/// or permission checks fail. On macOS, where the parent passes on entries that allow access, it
/// also fails if the new directory is not empty once they are gone, because an account that one of
/// them names can have put something into it. It fails so for every such entry, also one that only
/// allows reading, and when another call of the same user was the one to put something there. That
/// directory stays with what it holds, under its temporary name, or under the final one where it
/// was made there. [`check_private_dir`] does not refuse it, so look at what is in it before you
/// use it.
///
/// On other errors an empty directory may remain with its initial permissions. On macOS those can
/// include entries that allow access, which [`check_private_dir`] does not refuse. It is the
/// temporary directory, unless it was made under its final name. A process that dies during the
/// call can leave such a directory too.
pub fn create_private_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let target = Target::open(path.as_ref())?;

    target.directory.create_private_dir(target.name)
}

/// Creates a private directory and every missing parent, and succeeds if the directory is there.
///
/// This is [`std::fs::create_dir_all`] with private directories: each one that the call creates is
/// private as one from [`create_private_dir`], a parent too. A directory that is already there is
/// neither checked nor changed, so start from one that you control, and call [`check_private_dir`]
/// to learn whether the last one is private.
///
/// As for `std`, a symlink to a directory counts as that directory, in the middle of the path and
/// at its end, and a Windows junction does too. [`check_private_dir`] and
/// [`PrivateDir::open`](crate::PrivateDir::open) refuse a link to the directory itself.
/// Private file operations, writes and locks by path refuse a link to the immediate parent.
/// [`read_file`](crate::read_file) and [`read_file_if_exists`](crate::read_file_if_exists) follow
/// it.
///
/// This does not sync the parent of each new directory, so a crash can undo the creation.
/// On Unix, open each such parent with [`File::open`](std::fs::File::open) and call
/// [`sync_all`](std::fs::File::sync_all) if the new names must survive a crash.
///
/// Concurrent calls can create the same directories and all succeed, with these exceptions:
///
/// - On Unix, if the umask removes the owner's write or search permission, another call can fail or
///   return before the creator restores that permission.
/// - On macOS, if [`create_private_dir`] uses the final name and the parent passes on ACL entries
///   that allow access, the creator fails if another call has already put something inside.
/// - On Windows, opening a new directory can fail with a sharing violation if the handle used to
///   move it stays open through all three retries.
///
/// # Errors
///
/// Returns [`InvalidInput`](ErrorKind::InvalidInput) for a reserved name such as `~x.KFS`, at the
/// end of the path or where the call would create it, and
/// [`AlreadyExists`](ErrorKind::AlreadyExists) if the path names something that is not a
/// directory. Otherwise fails as [`create_private_dir`] does for the directory that could not be
/// created. The parents that were created before it stay.
///
/// # Examples
///
/// ```
/// use kelson_fs::{check_private_dir, create_private_dir_all};
/// # let root = tempfile::tempdir()?;
/// # let dir = root.path().join("app/state");
///
/// create_private_dir_all(&dir)?;
/// // An earlier run can have made it, so check it.
/// check_private_dir(&dir)?;
/// #
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn create_private_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    // This accepts trailing separators and "." components.
    let path = directory_itself(path.as_ref());
    // `create_private_dir` rejects such a name for a directory that is there too.
    if let Some(name) = path.file_name() {
        reject_reserved(name)?;
    }

    create_missing(path)
}

/// Checks whether a directory can hold private sidecars.
///
/// On Unix the effective user must own the directory and only that user may write
/// to it. Other users may still read it, so create files in it with mode `0600`.
/// On macOS its ACL is not checked. An entry that allows access lets that account in, and one
/// that new files inherit also applies to the sidecars that another library creates there.
/// On Windows the current process user must own the directory. The directory must
/// have a protected DACL granting full access only to that user, inheritable by
/// files and subdirectories.
///
/// # Errors
///
/// Fails if the directory cannot be opened or does not meet these requirements.
pub fn check_private_dir(path: impl AsRef<Path>) -> io::Result<()> {
    Directory::open(directory_itself(path.as_ref()))?.check_private_dir()
}

// Creates `path` and its missing parents, unless it is a directory or a link to one.
fn create_missing(path: &Path) -> io::Result<()> {
    // As for `std`, a root and the empty parent of a relative path need nothing.
    let Some(parent) = path.parent() else {
        return Ok(());
    };

    if path.is_dir() {
        return Ok(());
    }

    let Some(name) = path.file_name() else {
        // A path that ends in ".." names a directory as soon as its parent is there.
        if matches!(path.metadata(), Err(error) if error.kind() == ErrorKind::NotFound) {
            create_missing(parent)?;
        }

        if path.metadata()?.is_dir() {
            return Ok(());
        }

        // Windows takes `file\sub\..` for the file.
        return Err(ErrorKind::NotADirectory.into());
    };

    let mut created = create_in(parent, name, path);
    if matches!(&created, Err(error) if error.kind() == ErrorKind::NotFound) {
        create_missing(parent)?;
        created = create_in(parent, name, path);
    }

    match created {
        // Another call made it meanwhile.
        Err(error) if error.kind() == ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        result => result,
    }
}

// Creates the private directory `path`, which is `name` in `parent`, as
// `Directory::create_private_dir` does. Unlike `create_private_dir`, it follows a symlink or
// junction that is the parent, as `std` does.
fn create_in(parent: &Path, name: &OsStr, path: &Path) -> io::Result<()> {
    let target = if parent.is_symlink() {
        Target::new(&Directory::open(&fs::canonicalize(parent)?)?, name)?
    } else {
        Target::open(path)?
    };

    target.directory.create_private_dir(target.name)
}
