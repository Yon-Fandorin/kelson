use std::{fs::File, io, thread, time::Duration};

use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;

pub fn open_after_rename(mut open: impl FnMut() -> io::Result<File>) -> io::Result<File> {
    const RETRY_DELAYS_MS: [u64; 3] = [1, 2, 4];

    // The new name of a file or directory can be visible before MoveFileExW closes its DELETE
    // handle. The caller keeps delete sharing disabled for as long as it holds what it opens.
    for delay_ms in RETRY_DELAYS_MS {
        match open() {
            Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => {
                thread::sleep(Duration::from_millis(delay_ms));
            },
            result => return result,
        }
    }

    open()
}

#[cfg(test)]
mod tests;
