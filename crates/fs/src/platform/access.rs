// How a file is opened for reading, locking or appending.
#[derive(Clone, Copy)]
pub enum Access {
    // Opens the file read-only.
    Read,
    // Opens the file read-only so that the caller can hold a shared lock.
    SharedLock,
    // Opens the file read-write so that the caller can hold an exclusive lock.
    ExclusiveLock,
    // Opens the file to read it and to write only at its end.
    Append,
}
