/// Default maximum number of UTF-8 bytes in one incoming or outgoing message (4 MiB).
pub const MAX_MESSAGE_SIZE: usize = 4 * 1024 * 1024;

// Reserve space for framing and control replies within the largest allocation.
pub fn limit(bytes: usize) -> usize {
    bytes.min(isize::MAX as usize - 128 * 1024)
}
