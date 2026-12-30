use std::io::{self, ErrorKind};

// Linux POSIX ACL version 2 has a four-byte header followed by eight-byte entries.
// Each entry holds a little-endian tag, permissions and an account ID.
pub fn set_acl_mode(acl: &mut [u8], mode: u32) -> io::Result<()> {
    const ACL_USER_OBJ: u16 = 0x01;
    const ACL_GROUP_OBJ: u16 = 0x04;
    const ACL_MASK: u16 = 0x10;
    const ACL_OTHER: u16 = 0x20;

    let [2, 0, 0, 0, entries @ ..] = acl else {
        return Err(ErrorKind::InvalidData.into());
    };

    let (entries, trailing) = entries.as_chunks_mut::<8>();
    if !trailing.is_empty() {
        return Err(ErrorKind::InvalidData.into());
    }

    let tag = |entry: &[u8; 8]| u16::from_le_bytes([entry[0], entry[1]]);
    let masked = entries.iter().any(|entry| tag(entry) == ACL_MASK);
    for entry in entries {
        let bits = match tag(entry) {
            ACL_USER_OBJ => mode >> 6,
            ACL_MASK => mode >> 3,
            ACL_GROUP_OBJ if !masked => mode >> 3,
            ACL_OTHER => mode,
            _ => continue,
        };

        entry[2..4].copy_from_slice(&((bits & 7) as u16).to_le_bytes());
    }

    Ok(())
}

#[cfg(test)]
mod tests;
