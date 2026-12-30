use crate::MAX_MESSAGE_SIZE;

pub fn fits_output(buffered: u32, bytes: usize, limit: usize) -> bool {
    u64::from(buffered) + bytes as u64 <= MAX_MESSAGE_SIZE.max(limit) as u64
}

#[cfg(test)]
mod tests;
