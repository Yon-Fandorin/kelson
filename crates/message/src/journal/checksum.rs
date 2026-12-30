//! Computes the checksum shared by journal writers and readers.

use crc::{CRC_32_ISCSI, Crc};
use uuid::Uuid;

use crate::{MessageKind, store::Entry};

// Use the stored integers even on platforms where SystemTime loses nanoseconds.
pub fn checksum(
    message: &Entry,
    topic: &str,
    created: i64,
    appended: i64,
    visible: Option<i64>,
    expires: Option<i64>,
) -> u32 {
    const CRC: Crc<u32> = Crc::<u32>::new(&CRC_32_ISCSI);
    let meta = &message.meta;
    let mut digest = CRC.digest();
    digest.update(meta.id.as_bytes());
    digest.update(meta.correlation_id.as_bytes());
    digest.update(&meta.version.to_be_bytes());
    digest.update(&created.to_be_bytes());
    digest.update(&appended.to_be_bytes());
    digest.update(&[(message.kind == MessageKind::Event) as u8]);
    for at in [visible, expires] {
        digest.update(&at.unwrap_or(-1).to_be_bytes());
    }

    for value in [
        Some(meta.source.as_bytes()),
        Some(topic.as_bytes()),
        meta.key.as_deref().map(str::as_bytes),
        meta.causation_id.as_ref().map(Uuid::as_ref),
    ] {
        digest.update(&value.map_or(-1, |v| v.len() as i64).to_be_bytes());
        if let Some(value) = value {
            digest.update(value);
        }
    }

    digest.update(&message.body);

    digest.finalize()
}
