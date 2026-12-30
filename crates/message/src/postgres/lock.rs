//! Transaction locks for submission keys, groups, topics and ordering keys.

use crc::{CRC_32_ISCSI, Crc};
use sqlx::{PgConnection, query, query_scalar};

use crate::Result;

// Applications share the advisory lock space and often use small class numbers.
// All journal versions running together must use the same classes.
pub const SUBMISSION: i32 = 0x6b65_6c01;
pub const GROUP: i32 = 0x6b65_6c02;
pub const TOPIC: i32 = 0x6b65_6c03;
pub const KEY: i32 = 0x6b65_6c04;
const KEY_BUCKETS: i32 = 1024;

pub fn hash(parts: &[&[u8]]) -> i32 {
    const CRC: Crc<u32> = Crc::<u32>::new(&CRC_32_ISCSI);
    let mut digest = CRC.digest();
    for part in parts {
        digest.update(&(part.len() as u64).to_be_bytes());
        digest.update(part);
    }

    digest.finalize() as i32
}

pub async fn topics<'a>(
    db: &mut PgConnection,
    routes: impl IntoIterator<Item = (&'a str, u32)>,
    shared: bool,
) -> Result<()> {
    let numbers = routes
        .into_iter()
        .map(|(name, version)| hash(&[name.as_bytes(), &version.to_be_bytes()]))
        .collect();

    acquire(db, TOPIC, numbers, shared).await
}

fn bucket(key: &[u8]) -> i32 {
    hash(&[key]) & (KEY_BUCKETS - 1)
}

pub async fn acquire(
    db: &mut PgConnection,
    class: i32,
    mut numbers: Vec<i32>,
    shared: bool,
) -> Result<()> {
    if numbers.is_empty() {
        return Ok(());
    }

    numbers.sort_unstable();
    numbers.dedup();
    let sql = if shared {
        "SELECT pg_advisory_xact_lock_shared($1, h) FROM unnest($2::int[]) h"
    } else {
        "SELECT pg_advisory_xact_lock($1, h) FROM unnest($2::int[]) h"
    };

    query(sql).bind(class).bind(numbers).execute(db).await?;

    Ok(())
}

pub async fn lock<'a>(
    db: &mut PgConnection,
    keys: impl IntoIterator<Item = &'a [u8]>,
) -> Result<()> {
    acquire(db, KEY, keys.into_iter().map(bucket).collect(), false).await
}

pub async fn try_lock(db: &mut PgConnection, key: &[u8]) -> Result<bool> {
    Ok(query_scalar("SELECT pg_try_advisory_xact_lock($1, $2)")
        .bind(KEY)
        .bind(bucket(key))
        .fetch_one(db)
        .await?)
}

#[cfg(test)]
mod tests;
