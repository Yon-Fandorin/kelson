# Local files

[All guides](../README.md)

Use `kelson-fs` on Linux, macOS or Windows with a local directory you control.
Calls block the current thread. You need Rust 1.101 or later.

Run `cargo new --bin counter`. Add this line under `[dependencies]` in
`counter/Cargo.toml`.

```toml
kelson-fs = "0.1"
```

## Update a counter

Put this code in `counter/src/main.rs`. Each run holds a lock on a separate
file while it reads the counter, increments it and saves the new value.

```rust
use kelson_fs::{LockMode, PrivateDir, create_private_dir_all};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    create_private_dir_all("state")?;
    let dir = PrivateDir::open("state")?;
    let _guard = dir.lock("starts.lock", LockMode::Exclusive)?;

    // A decimal u64 takes at most 20 bytes.
    let starts = match dir.read_private_if_exists("starts", 20)? {
        Some(bytes) => std::str::from_utf8(&bytes)?.parse::<u64>()?,
        None => 0,
    };

    let next = starts.checked_add(1).ok_or("counter overflow")?;
    dir.write_private("starts", next.to_string())?;
    println!("{next}");

    Ok(())
}
```

Run `cargo run` twice in the new project. The first run prints `1` and the
second prints `2`. If the write returns `WriteError::AfterPublish`, the new
value is already visible. Retrying the increment could count one start twice.

## Choose a file operation

Use `read_file` to read a regular file up to a byte limit. It follows links
and skips the owner and permission checks. Use `read_file_if_exists` if a
missing file should give you `None`. If you already have a `std::fs::File`,
`read_open_file` applies the limit to the bytes left at its current position.

Compare `FileStamp::of(&file)?` before and after reading to detect changes to
the open file. On Unix, `FileStamp::from(&metadata)` saves a lookup if you
already have the metadata. If the stamps differ, retry the read because on Unix
`write_private` can replace the file and change the old file's stamp without
changing the bytes you read. Even timestamps stored in nanoseconds can advance
in millisecond steps and miss a quick rewrite of the same length.
On Windows, restoring the modification time also hides a same-length rewrite.
Check attributes, ownership and permissions separately if you rely on them.

Use `create_private` to initialize private state once, `write_private`
to save it, and `read_private` to load it with a byte limit, or
`read_private_if_exists` where there may be no file yet. For the metadata
and bytes together, use `read_private_snapshot` or
`read_private_snapshot_if_exists`. Both also work on a `PrivateDir`.

Use `write_file` to save a document. On Unix a new file gets the permissions
of `std::fs::write`. On Windows the process user owns the new file and it
inherits the directory's access permissions. If another writer creates the file
first, `write_file` tries once to replace it.

To require an existing file, use `replace_existing`. Both functions preserve
the original file's supported access permissions on replacement. On Linux
and macOS this includes its access ACL.

If you write the temporary file yourself on Unix, call `copy_permissions` with
both files open after the last write and before the rename. Check the owner and
group yourself.

On Unix, replacement and permission copying clear the setuid and setgid bits.
On macOS they skip permissions the ACL library cannot name, even in deny
entries. A copied denial of deletion can also keep you from renaming or
removing a temporary file you wrote yourself.

## Coordinate access

`create_private_dir_all` leaves existing directories as they are. Check the
directory with `check_private_dir` or open it with `PrivateDir::open`.
Leave names matching `~*.KFS` (ASCII case-insensitive) for temporary files. For
a read-modify-write operation, hold a `FileLock` on a separate file throughout
the update. All writers must use the same lock file. With atomic replacement,
a successful read returns one whole version without a lock. If a writer changes
the file in place, as with `open_private_append`, take the same lock in shared
mode while reading.

When several files belong together, such as a lock and the state it protects, open
their directory once with `PrivateDir` and pass it file names. Its calls stay in
that directory even if the path later names another one.
If the directory is deleted, reads, writes, locks and removals fail with an
error other than "not found", so you do not mistake it for a first run. On Windows
the directory and its real parent directories cannot be renamed or deleted while a
`PrivateDir` is open. A junction or link in the path can still change, and the
`PrivateDir` keeps the directory it resolved when it was opened.

`dir.names()?` skips reserved temporary names. Even if it yields nothing,
temporary entries can remain. Use `dir.names_with_leftovers()?` to include
them. Before calling `dir.remove_leftovers(&guard)`, take the exclusive lock
that all writers in that directory use.

## Open a directory without following links on Unix

Use `open_dir_nofollow(path)` for an absolute path or
`open_dir_nofollow_at(&dir, relative)` to start from an open `File`. The
absolute path can use `..` to reach a parent directory. The relative path
cannot contain `..`. An empty relative path reopens the directory with
its own read position. Both functions return a `File` and skip privacy checks.
On Linux and macOS you need search permission on the intermediate directories
and list permission on the destination.

A symlink anywhere in the path gives `Some(Refusal::Symlink)` from
`refusal(&error)`. On macOS, `/tmp` and `/var` are symlinks. Use
`/private/tmp` and `/private/var` to open those directories directly.

The [API documentation](https://docs.rs/kelson-fs) lists the filesystem requirements
and the privacy checks for each platform.
