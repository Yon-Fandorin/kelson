use std::{fs, time::Duration};

use kelson_message::{JobQuery, Kind, Result, SqliteOptions, SqliteStore, Status};
use tempfile::tempdir;
use tokio::time::timeout;

use crate::{
    reports::{Build, Warm, reports},
    scenarios::{cleanup, interrupted, replay, retained_key, retry_dead, shutdown},
};

#[tokio::test]
async fn a_retained_key_outlives_a_restart_and_both_queues_report_their_own_sequences() -> Result<()>
{
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    retained_key(SqliteStore::open(&path).await?, async || {
        SqliteStore::open_existing(&path).await
    })
    .await
}

#[tokio::test]
async fn a_dead_delivery_retries_in_place_without_publishing_its_failed_outputs() -> Result<()> {
    let dir = tempdir()?;
    retry_dead(SqliteStore::open(dir.path().join("jobs")).await?).await
}

#[tokio::test]
async fn new_subscribers_replay_retained_events_and_old_ones_require_explicit_removal() -> Result<()>
{
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    replay(SqliteStore::open(&path).await?, async || {
        SqliteStore::open_existing(&path).await
    })
    .await
}

#[tokio::test]
async fn disk_pressure_leaves_room_for_results_and_follow_ups() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    let id = reports(SqliteStore::open(&path).await?)?
        .send(Build { month: 5 })
        .await?;

    let store = SqliteOptions::default()
        .min_free_bytes(u64::MAX)
        .open(&path)
        .await?;
    let app = reports(store)?;
    assert_eq!(
        app.send(Build { month: 6 }).await.unwrap_err().kind(),
        Kind::Unavailable
    );

    let mut mixed = app.cx();
    let job = mixed.send(Build { month: 7 })?;
    let volatile = mixed.send(Warm)?;
    assert_eq!(mixed.commit().await.unwrap_err().kind(), Kind::Unavailable);
    assert_eq!(app.status(job).await?, None);
    assert_eq!(app.status(volatile).await?, None);

    let warm = app.send(Warm).await?;
    assert_eq!(app.drain().await?.len(), 4);
    assert_eq!(app.status(id).await?, Some(Status::Succeeded));
    assert_eq!(app.status(warm).await?, Some(Status::Succeeded));
    assert_eq!(app.jobs(JobQuery::new("mail")).await?.len(), 1);

    Ok(())
}

#[tokio::test]
async fn the_worker_repeats_cleanup_until_the_last_page() -> Result<()> {
    let dir = tempdir()?;
    cleanup(SqliteStore::open(dir.path().join("jobs")).await?).await
}

#[tokio::test]
async fn stopping_the_service_returns_an_interrupted_job_for_restart() -> Result<()> {
    let dir = tempdir()?;
    interrupted(SqliteStore::open(dir.path()).await?, async || {
        SqliteStore::open_existing(dir.path()).await
    })
    .await
}

#[tokio::test]
async fn shutdown_returns_unstarted_leases_without_spending_an_attempt() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    shutdown(SqliteStore::open(&path).await?, async || {
        SqliteStore::open_existing(&path).await
    })
    .await
}

#[tokio::test]
async fn unrelated_files_are_allowed_outside_the_data_directory() -> Result<()> {
    let dir = tempdir()?;
    fs::create_dir(dir.path().join("lost+found"))?;
    SqliteStore::open(dir.path()).await?;

    Ok(())
}

#[tokio::test]
async fn immediate_reopen_waits_for_the_previous_writer() -> Result<()> {
    let dir = tempdir()?;
    timeout(Duration::from_secs(10), async {
        let mut store = SqliteStore::open(dir.path()).await?;
        for _ in 0..50 {
            drop(store);
            store = SqliteStore::open_existing(dir.path()).await?;
        }

        Ok(())
    })
    .await?
}
