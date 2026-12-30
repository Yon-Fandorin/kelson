//! A relative path is used as given, so it works even when the absolute path of the working
//! directory cannot be used.

#![cfg(unix)]

use std::{
    env,
    error::Error,
    fs::{self, File, Permissions},
    io,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
};

use kelson_fs::{
    FileLock, LockMode, check_private_dir, create_private_dir, read_private, write_private,
};
use tempfile::tempdir;

#[test]
fn a_parent_of_the_working_directory_that_cannot_be_searched_does_not_matter() {
    in_child(
        "a_parent_of_the_working_directory_that_cannot_be_searched_does_not_matter",
        || {
            fs::create_dir_all("outer/inner").unwrap();
            env::set_current_dir("outer/inner").unwrap();
            fs::set_permissions("..", Permissions::from_mode(0o600)).unwrap();
            let _restore = RestoreAccess("..");

            use_private_state().unwrap();
        },
    )
    .unwrap();
}

#[test]
fn a_working_directory_with_a_very_long_absolute_path_does_not_matter() {
    in_child(
        "a_working_directory_with_a_very_long_absolute_path_does_not_matter",
        || {
            // The absolute path passes the 1,024 bytes that macOS can report for a directory.
            let segment = "d".repeat(200);
            for _ in 0..6 {
                fs::create_dir(&segment).unwrap();
                env::set_current_dir(&segment).unwrap();
            }

            use_private_state().unwrap();
        },
    )
    .unwrap();
}

// Gives the owner access to the directory again when dropped, also after a failed assertion, so
// that the temporary directory can be removed.
struct RestoreAccess(&'static str);

impl Drop for RestoreAccess {
    fn drop(&mut self) {
        let _ = fs::set_permissions(self.0, Permissions::from_mode(0o700));
    }
}

fn use_private_state() -> Result<(), Box<dyn Error>> {
    create_private_dir("state")?;
    check_private_dir("state")?;
    let _guard = FileLock::acquire("state/lock", LockMode::Exclusive)?;
    write_private("state/f", "1")?;
    assert_eq!(read_private("state/f", 1)?, b"1");

    Ok(())
}

// Runs `test` in another process of this test binary, because it changes the working directory.
// `name` is the calling test.
fn in_child(name: &str, test: impl FnOnce()) -> io::Result<()> {
    const PROBE: &str = "KELSON_FS_WORKING_DIRECTORY_PROBE";
    const MARKER: &str = ".kelson-fs-working-directory-probe";
    const DONE: &str = "done";

    // An inherited environment variable alone must not turn the parent into a child.
    if env::var_os(PROBE).is_some() && Path::new(MARKER).try_exists()? {
        let done = env::current_dir()?.join(DONE);
        test();
        File::create_new(done)?;

        return Ok(());
    }

    let dir = tempdir()?;
    File::create_new(dir.path().join(MARKER))?;
    let status = Command::new(env::current_exe()?)
        .args(["--exact", name])
        .current_dir(dir.path())
        .env(PROBE, "1")
        .status()?;

    assert!(status.success());
    // A name that matches no test would also exit successfully.
    assert!(dir.path().join(DONE).is_file(), "the child did not run");

    Ok(())
}
