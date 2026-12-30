//! Holds the directory lock across connection replacements.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    fs::{self, File, TryLockError},
    io::{self, Read},
    path::{self, Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

#[cfg(unix)]
use kelson_fs::PrivateDir;
use kelson_fs::{
    FileLock, LockMode, check_private_dir, create_private, create_private_dir,
    create_private_dir_all, is_reserved_name, private_metadata, private_sidecar_metadata,
};
use rusqlite::{Connection, MAIN_DB, OpenFlags, config::DbConfig};

use super::error::{refused, unavailable};
use crate::{Error, Kind, Result, store::LOCK_WAIT};

const LOCK: &str = "journal.lock";
const DATABASE: &str = "journal.sqlite3";
const APPLICATION: i32 = i32::from_be_bytes(*b"KLSN");
const FORMAT: i32 = 1;

pub struct Directory {
    path: PathBuf,
    _lock: FileLock,
}

impl Directory {
    pub fn open(root: &Path, create: bool) -> Result<Self> {
        let root = path::absolute(root)?;
        if create {
            #[cfg(unix)]
            create_root(&root, |dir| File::open(dir)?.sync_all())?;
            #[cfg(not(unix))]
            create_private_dir_all(&root)?;
        }

        let deadline = Instant::now() + LOCK_WAIT;
        let path = root.join(LOCK);
        let lock = loop {
            // The previous writer can still be releasing the directory after its last handle drops.
            match FileLock::try_acquire(&path, LockMode::Exclusive) {
                Ok(lock) => break lock,
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(10))
                },
                Err(TryLockError::WouldBlock) => {
                    return Err(unavailable("journal is already open"));
                },
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
        };

        if lock.file().metadata()?.len() != 0 {
            return Err(refused("unexpected journal lock contents"));
        }

        #[cfg(unix)]
        check_private_dir(&root)?;

        let data = root.join("data");
        if !data.try_exists()? {
            if !create {
                return Err(Error::from_kind(Kind::NotFound)
                    .context("no journal in this directory, create it with SqliteStore::open"));
            }

            create_private_dir(&data)?;
        }

        check_private_dir(&data)?;
        let path = data.join(DATABASE);
        if !inspect(&data)? {
            if !create {
                return Err(Error::from_kind(Kind::NotFound)
                    .context("no journal in this directory, create it with SqliteStore::open"));
            }

            #[cfg(unix)]
            PrivateDir::open(&root)?.sync_all()?;
            create_private(&path, database()?)?;
        }

        Ok(Self { path, _lock: lock })
    }

    pub fn connect(&self) -> Result<Connection> {
        let db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.set_prepared_statement_cache_capacity(64);
        db.busy_timeout(Duration::from_millis(25))?;
        db.execute_batch(
            "PRAGMA trusted_schema = OFF;
             PRAGMA foreign_keys = ON;
             PRAGMA fullfsync = ON;
             PRAGMA checkpoint_fullfsync = ON;
             PRAGMA synchronous = FULL;",
        )?;

        db.pragma_update(None, "journal_size_limit", 16 * 1024 * 1024)?;
        let mode: String = db.query_one("PRAGMA journal_mode", [], |r| r.get(0))?;
        if mode != "wal" || db.is_readonly(MAIN_DB)? {
            return Err(refused("journal requires a writable WAL database"));
        }

        #[cfg(windows)]
        for name in ["journal.sqlite3-wal", "journal.sqlite3-shm"] {
            private_sidecar_metadata(self.path.with_file_name(name))?;
        }

        Ok(db)
    }
}

#[cfg(unix)]
pub fn create_root(root: &Path, mut sync: impl FnMut(&Path) -> io::Result<()>) -> io::Result<()> {
    let mut parents = Vec::new();
    for dir in root.ancestors() {
        if dir.try_exists()? {
            break;
        }

        if let Some(parent) = dir.parent() {
            parents.push(parent);
        }
    }

    create_private_dir_all(root)?;
    for parent in parents {
        sync(parent)?;
    }

    Ok(())
}

fn inspect(dir: &Path) -> Result<bool> {
    let mut found = false;
    let mut sidecars = false;

    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        match entry.file_name().to_str() {
            Some(name) if is_reserved_name(name) => {},
            Some(DATABASE) => {
                let metadata = private_metadata(entry.path())?;
                #[cfg(unix)]
                if metadata.permissions().mode() & 0o777 != 0o600 {
                    return Err(refused("journal database must have mode 0600"));
                }

                if metadata.len() < 72 {
                    return Err(refused("incomplete journal database"));
                }

                found = true;
            },
            Some("journal.sqlite3-wal" | "journal.sqlite3-shm") => {
                private_sidecar_metadata(entry.path())?;
                sidecars = true;
            },
            _ => return Err(refused("unexpected file in journal data directory")),
        }
    }

    if !found {
        if sidecars {
            return Err(refused("journal sidecars without a database"));
        }

        return Ok(false);
    }

    let path = dir.join(DATABASE);
    let mut header = [0; 20];
    File::open(&path)?.read_exact(&mut header)?;
    if &header[..16] != b"SQLite format 3\0" || header[18..] != [2, 2] {
        return Err(refused("expected a SQLite journal in WAL mode"));
    }

    // Read the version including outstanding WAL frames without rewriting an old journal.
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    db.execute_batch("PRAGMA query_only = ON;")?;
    let id: i32 = db.query_one("PRAGMA application_id", [], |r| r.get(0))?;
    let version: i32 = db.query_one("PRAGMA user_version", [], |r| r.get(0))?;
    if id != APPLICATION {
        return Err(refused("database is not a kelson journal"));
    }

    if version != FORMAT {
        return Err(refused(&format!(
            "unsupported journal format {version}, expected {FORMAT}"
        )));
    }

    Ok(true)
}

// Publish a complete, private database atomically, including its WAL format and version.
fn database() -> Result<Vec<u8>> {
    let mut db = Connection::open_in_memory()?;
    // Incremental vacuum must be enabled before creating the first table.
    db.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    db.execute_batch(include_str!("schema.sql"))?;
    db.pragma_update(None, "application_id", APPLICATION)?;
    db.pragma_update(None, "user_version", FORMAT)?;
    let mut bytes = db.serialize(MAIN_DB)?.to_vec();
    // SQLite cannot enable WAL in memory. These are the file's write and read versions.
    bytes
        .get_mut(18..20)
        .ok_or_else(|| io::Error::other("missing database header"))?
        .fill(2);

    Ok(bytes)
}
