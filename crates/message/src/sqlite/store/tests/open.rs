//! Checks directory locking, file permissions and journal format validation on open.

use std::{fs, sync::Arc, time::Instant};

use rusqlite::Connection;
use tokio::time::timeout;

use super::fixture::*;
use crate::{Kind, store::LOCK_WAIT, tests::tempdir};

#[tokio::test]
async fn the_lock_and_format_are_checked_before_writing() {
    let dir = tempdir().unwrap();
    let open_here = |create| open(dir.path(), create, Arc::default());
    let error = open_here(false).await.unwrap_err();
    assert_eq!(error.kind(), Kind::NotFound);
    assert!(error.to_string().contains("SqliteStore::open"));

    let first = open_here(true).await.unwrap();
    let start = Instant::now();
    let locked = timeout(LOCK_WAIT * 2, open_here(true)).await.unwrap();
    assert!(matches!(locked, Err(e) if e.kind() == Kind::Unavailable));
    assert!(start.elapsed() >= LOCK_WAIT);

    close(first).await.unwrap();

    let path = dir.path().join("data/journal.sqlite3");
    let db = Connection::open(&path).unwrap();
    let version: i32 = db
        .query_one("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 1);

    db.pragma_update(None, "user_version", 2).unwrap();
    drop(db);

    assert!(
        matches!(open_here(true).await, Err(e) if e.to_string().contains("format 2, expected 1"))
    );
    let version: i32 = Connection::open(path)
        .unwrap()
        .query_one("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 2);
}

#[tokio::test]
async fn opening_checks_the_version_in_the_wal_without_checkpointing_it() {
    use rusqlite::config::DbConfig;

    let dir = tempdir().unwrap();
    let store = open(dir.path(), true, Arc::default()).await.unwrap();
    close(store).await.unwrap();
    let path = dir.path().join("data/journal.sqlite3");
    let before = fs::read(&path).unwrap();

    let db = Connection::open(&path).unwrap();
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    db.pragma_update(None, "user_version", 2).unwrap();
    drop(db);

    let result = open(dir.path(), false, Arc::default()).await;
    assert!(matches!(result, Err(e) if e.to_string().contains("format 2, expected 1")));
    assert_eq!(fs::read(path).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn creating_nested_directories_syncs_each_new_name_from_the_bottom_up() {
    use crate::sqlite::storage::create_root;

    let dir = tempdir().unwrap();
    let root = dir.path().join("state/jobs");
    let mut synced = Vec::new();
    create_root(&root, |parent| {
        assert!(root.is_dir());
        synced.push(parent.to_owned());

        fs::File::open(parent)?.sync_all()
    })
    .unwrap();
    assert_eq!(synced, [dir.path().join("state"), dir.path().to_owned()]);
}

#[cfg(unix)]
#[tokio::test]
async fn the_database_and_sidecars_are_private() {
    use std::os::unix::fs::PermissionsExt;

    let f = Fixture::new().await;
    let data = f.dir.path().join("data");
    for name in [
        "journal.sqlite3",
        "journal.sqlite3-wal",
        "journal.sqlite3-shm",
    ] {
        assert_eq!(
            fs::metadata(data.join(name)).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    close(f.store).await.unwrap();
    fs::set_permissions(
        data.join("journal.sqlite3"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    assert!(open(f.dir.path(), true, f.clock).await.is_err());
}

#[tokio::test]
async fn opening_tolerates_an_idle_reader() {
    let f = Fixture::new().await;
    let reader = f.db();
    reader.execute_batch("SELECT * FROM journal").unwrap();
    let _f = f.restart().await;
}
