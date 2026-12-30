# kelson-fs

Write files atomically, limit how much you read and lock shared state on
Linux, macOS and Windows. All calls are synchronous.

Add these lines to `Cargo.toml`. You need Rust 1.101 or later.

```toml
[dependencies]
kelson-fs = "0.1"
tempfile = "3" # Only the examples need a scratch directory.
```

```rust
use kelson_fs::{create_private, read_private};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("token");

    create_private(&path, b"secret")?;
    assert_eq!(read_private(&path, 1024)?, b"secret");

    Ok(())
}
```

`create_private` returns an error if the file already exists and leaves that
file alone. The read fails if the file exceeds 1,024 bytes. In your app, use a
directory you control on a local filesystem.

- **Write** a document with `write_file`. It keeps an existing file's access
  permissions. On Unix a new file gets the permissions of `std::fs::write`.
  On Windows the process user owns it and it inherits the directory's DACL.
  Use `replace_existing` if a missing file should be an error. For private
  data, use `write_private`.
- **Read** a regular file with `read_file` or `read_file_if_exists`. Both
  follow links and enforce a byte limit without checking the owner or
  permissions. The second returns `None` if the file is missing.
  Use `read_open_file` to read from an open file's current position.
- **Read private state** with `read_private_if_exists` if a missing file
  should give you `None`. For metadata and bytes from the same open file,
  use `read_private_snapshot` or `read_private_snapshot_if_exists`.
- **Detect changes** by comparing `FileStamp::of(&file)?` before and after
  reading. If the stamps differ, retry the read because on Unix a rename or
  a change in hard link count can change the stamp without changing the contents.
  Even timestamps stored in nanoseconds can miss a quick same-length rewrite.
  On Windows, restoring the modification time also hides such a rewrite.
- **Append** to a log with `open_private_append`.
- **Lock** a separate file with `FileLock` to coordinate updates.
- **Check** a directory with `check_private_dir`. Use `refusal` to find out
  why a file or directory failed a check.

The crate has no optional Cargo features.

On Unix, call `copy_permissions` after the last write to a temporary file and
before renaming it. This copies the source's permission bits and, on Linux and
macOS, its access control list (ACL). The target's owner and group stay
unchanged.
Use `copy_permissions_with_mode` to copy the ACL with different bits, for
example to limit access for a new group. On Linux and macOS,
`set_exact_permissions` sets the bits and clears the ACL.

On Unix, document replacements and both permission copy functions clear the
setuid and setgid bits. On macOS they skip permissions the ACL library
cannot name, even in deny entries.

## Several files in one directory

`PrivateDir` opens a directory once. Pass it file names to keep a lock and
the files it protects together, even if the path later points elsewhere.

```rust
use kelson_fs::{LockMode, PrivateDir, create_private_dir};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("state");
    create_private_dir(&path)?;

    let dir = PrivateDir::open(&path)?;
    let _guard = dir.lock("lock", LockMode::Exclusive)?;
    dir.write_private("token", b"secret")?;
    assert_eq!(dir.read_private("token", 1024)?, b"secret");

    Ok(())
}
```

Use `create_private_dir_all` to create missing parents. It leaves existing
directories unchanged, so check the result with `check_private_dir`.

`PrivateDir::names` skips temporary names matching `~*.KFS` (ASCII
case-insensitive). Use `names_with_leftovers` to check whether the directory
is empty. A temporary file may still belong to an active writer.

On Unix, `open_dir_nofollow` opens an absolute path and follows `..` to the
parent directory. `open_dir_nofollow_at` starts at an open directory and
rejects `..`. Both reject symlinks anywhere in the path,
including `/tmp` and `/var` on macOS. Neither checks for privacy.

On Windows, an open `PrivateDir` prevents renaming or deleting the directory
and its real parents. A junction in the path can still change.

## Limits

- Use a local filesystem with atomic rename and file locking. Network shares
  are unsupported. Keep the file and its immediate parent free of symlinks
  and Windows reparse points, except when using `read_file` or
  `read_file_if_exists`. `create_private_dir_all` follows links to directories.
- Private files must belong to the current user. On Unix, group and other
  permission bits must be clear. On Windows, the file needs a protected
  access control list (DACL) granting full access only to that user.
- On macOS, checks skip the ACLs of existing files and directories.
  Avoid directories that pass on grants to other users.
  A user who opens a new file before the crate removes an inherited grant
  can still read what you write later. A rule that denies deletion can
  leave a temporary file behind.
- Atomic writes can overwrite each other. Hold the same lock from the first
  read through the write. A successful read during atomic replacement sees
  one whole version. For in-place updates such as appends, take the writers'
  lock in shared mode while reading.
- `WriteError::AfterPublish` means the new contents are already visible.
  Retrying an increment could count it twice. On Windows a directory
  change may be lost in a crash.

## Documentation

- [API documentation](https://docs.rs/kelson-fs)
- [Local files guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/files.md)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
