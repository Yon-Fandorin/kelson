//! Checks submission thresholds and recovery from a full disk.

use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

use rusqlite::ffi;
use tokio::time::{sleep, timeout};

use super::fixture::*;
use crate::{
    Error, Kind, MAX_PAYLOAD, Result, Retention, SqliteOptions, Status,
    sqlite::{
        prune,
        request::{Policy, Request},
        store::reclaim,
    },
    store::{Outcome, Store, Submit},
    tests::tempdir,
};

// Windows reports the free space of the volume that a missing path would be on.
#[cfg(unix)]
#[test]
fn a_missing_data_directory_does_not_substitute_the_parent_volumes_free_space() -> Result<()> {
    use crate::sqlite::space::Monitor;

    let dir = tempdir()?;
    let pressure = AtomicBool::new(false);
    Monitor::new(dir.path(), Some(u64::MAX)).check(&pressure);
    assert!(!pressure.load(Relaxed));

    fs::create_dir(dir.path().join("data"))?;
    Monitor::new(dir.path(), Some(u64::MAX)).check(&pressure);
    assert!(pressure.load(Relaxed));

    Ok(())
}

#[tokio::test]
async fn pruning_returns_free_pages_to_disk_only_under_pressure() -> Result<()> {
    let f = Fixture::new().await;
    let mut original = event(1);
    original.body = vec![0; 128 * 1024].into();
    f.put(vec![original]).await;
    f.advance(Duration::from_hours(24));
    let db = f.db();
    let file = f.dir.path().join("data/journal.sqlite3");
    let free = || db.query_one("PRAGMA freelist_count", [], |row| row.get::<_, i64>(0));

    prune(&f.store, Retention::default()).await?;
    db.query_one("PRAGMA wal_checkpoint", [], |_| Ok(()))?;
    let pages = free()?;
    let size = fs::metadata(&file)?.len();
    assert!(pages > 0);

    close(f.store).await?;
    let store = SqliteOptions::default()
        .min_free_bytes(u64::MAX)
        .open(f.dir.path())
        .await?;
    prune(&store, Retention::default()).await?;
    assert!(free()? < pages);
    assert!(fs::metadata(file)?.len() < size);

    Ok(())
}

#[tokio::test]
async fn reclamation_waits_for_the_next_sweep_when_a_reader_holds_the_wal() -> Result<()> {
    let f = Fixture::new().await;
    let mut originals = Vec::new();
    for n in 1..=3 {
        let mut original = event(n);
        original.body = vec![0; MAX_PAYLOAD].into();
        originals.push(original);
    }

    f.put(originals).await;
    f.advance(Duration::from_hours(24));
    prune(&f.store, Retention::default()).await?;
    let db = f.db();
    close(f.store).await?;
    let store = SqliteOptions::default()
        .min_free_bytes(u64::MAX)
        .open(f.dir.path())
        .await?;
    let free = || db.query_one("PRAGMA freelist_count", [], |row| row.get::<_, i64>(0));

    db.execute_batch("BEGIN")?;
    let before = free()?;
    assert!(before > 256);
    // The second sweep starts with the WAL that the reader keeps from the first.
    for _ in 0..2 {
        timeout(Duration::from_secs(30), prune(&store, Retention::default()))
            .await
            .expect("a reader must not stall pruning")?;
    }

    db.execute_batch("ROLLBACK")?;
    let remaining = free()?;
    assert_eq!(before - remaining, 256);

    prune(&store, Retention::default()).await?;
    assert_eq!(free()?, 0);

    Ok(())
}

#[tokio::test]
async fn reclamation_waits_for_another_writer_until_its_caller_gives_up() -> Result<()> {
    let f = Fixture::new().await;
    let db = f.db();
    db.execute_batch("BEGIN IMMEDIATE")?;
    let mut waiting = Box::pin(reclaim(&f.store));
    let early = timeout(Duration::from_millis(200), waiting.as_mut()).await;
    assert!(early.is_err());
    db.execute_batch("ROLLBACK")?;
    waiting.await?;

    db.execute_batch("BEGIN IMMEDIATE")?;
    let abandoned = timeout(Duration::from_millis(200), reclaim(&f.store)).await;
    assert!(abandoned.is_err());
    timeout(Duration::from_secs(5), close(f.store))
        .await
        .expect("an abandoned reclamation must not keep the writer running")?;

    Ok(())
}

#[tokio::test]
async fn pressure_refuses_only_new_submissions_until_twice_the_threshold() {
    let f = Fixture::new().await;
    disk_space(&f.store, 4, 100);
    assert_eq!(
        f.store
            .submit(new(vec![command(1)]))
            .await
            .unwrap_err()
            .kind(),
        Kind::Unavailable
    );
    f.store
        .submit(Submit::FollowUp(vec![command(2)]))
        .await
        .unwrap();

    let lease = f.take(GROUP).await.lease;
    assert_eq!(
        f.finish(lease, Outcome::Succeeded(vec![command(3)])).await,
        Status::Succeeded
    );

    disk_space(&f.store, 9, 100);
    assert!(f.store.submit(new(vec![command(1)])).await.is_err());

    disk_space(&f.store, 10, 100);
    f.put(vec![command(1)]).await;

    disk_space(&f.store, 1 << 30, 100 << 30);
    f.put(vec![command(4)]).await;
}

#[tokio::test]
async fn disk_full_during_sql_allows_pruning_before_retry() {
    use std::sync::atomic::AtomicU64;

    let f = Fixture::new().await;
    f.put(vec![event(1)]).await;
    f.advance(Duration::from_hours(24));
    let db = f.db();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();

    let mut write = Box::pin(
        f.store
            .call(Arc::new(AtomicU64::new(0)), |j, tries: &AtomicU64| {
                let pass = tries.fetch_add(1, Relaxed);
                if pass < 2 && j.db.prepare("SELECT 1 FROM messages")?.exists([])? {
                    return Err(disk_full());
                }

                Ok(pass)
            }),
    );

    let mut prune = Box::pin(f.store.prune(Retention::default()));
    assert!(poll(write.as_mut()).is_pending());
    assert!(poll(prune.as_mut()).is_pending());
    db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(prune.await.unwrap().removed, 1);
    assert_eq!(write.await.unwrap(), 1);
}

#[tokio::test]
async fn disk_full_stops_reclamation_without_retrying_ahead_of_writes() -> Result<()> {
    let f = Fixture::new().await;
    let reclaim = Request::send(
        f.store.tx.clone(),
        AtomicBool::new(false),
        |_, tried: &AtomicBool| {
            if !tried.swap(true, Relaxed) {
                return Err(disk_full());
            }

            Ok(())
        },
        0,
        Policy::Reclaim,
        |_, ()| (),
    );

    f.store.submit(Submit::FollowUp(vec![command(1)])).await?;
    assert!(reclaim.await?.is_err());
    assert_eq!(f.status(1).await, Some(Status::Pending));

    Ok(())
}

fn disk_full() -> Error {
    rusqlite::Error::SqliteFailure(ffi::Error::new(ffi::SQLITE_FULL), None).into()
}

#[tokio::test]
async fn the_idle_writer_resamples_space_and_resumes_submissions() {
    let dir = tempdir().unwrap();
    let store = SqliteOptions::default()
        .min_free_bytes(0)
        .open(dir.path())
        .await
        .unwrap();
    store.flush().await.unwrap();
    disk_space(&store, 4, 100);
    assert!(store.submit(new(vec![event(1)])).await.is_err());
    timeout(Duration::from_secs(30), async {
        while store.low_space.load(Relaxed) {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    store.submit(new(vec![event(2)])).await.unwrap();
}
