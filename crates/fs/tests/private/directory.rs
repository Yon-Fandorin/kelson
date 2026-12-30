#[cfg(unix)]
use std::{
    env,
    fs::{File, Permissions},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
};
use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    process::Command,
    sync::Barrier,
    thread,
};

use kelson_fs::{
    Refusal, check_private_dir, create_private, create_private_dir, create_private_dir_all, refusal,
};
#[cfg(unix)]
use rustix::{
    fs::Mode,
    process::{geteuid, umask},
};
use tempfile::tempdir;

use super::support::private_dir;

#[test]
fn private_directory_creation_never_changes_an_existing_directory() {
    let (_root, dir) = private_dir().unwrap();
    check_private_dir(&dir).unwrap();
    let path = dir.join("state");
    create_private(&path, b"private").unwrap();
    // A mode that creation does not choose shows whether it was reset.
    #[cfg(unix)]
    fs::set_permissions(&dir, Permissions::from_mode(0o755)).unwrap();

    let error = create_private_dir(&dir).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert!(error.raw_os_error().is_some());
    #[cfg(unix)]
    assert_eq!(dir.metadata().unwrap().mode() & 0o777, 0o755);
    assert_eq!(fs::read(&path).unwrap(), b"private");
}

#[cfg(unix)]
#[test]
fn a_directory_that_exists_is_reported_also_where_none_can_be_made() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    create_private_dir(&path).unwrap();
    fs::set_permissions(&dir, Permissions::from_mode(0o500)).unwrap();

    let result = create_private_dir(&path);
    // Lets the temporary directory be removed.
    fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(result.unwrap_err().kind(), ErrorKind::AlreadyExists);
}

#[test]
fn private_directory_creation_rejects_reserved_names_and_trailing_separators() {
    let root = tempdir().unwrap();

    for name in ["~x.KFS", "~MiXeD.kFs"] {
        let path = root.path().join(name);
        let result = create_private_dir(&path);
        assert!(
            matches!(&result, Err(e) if e.kind() == ErrorKind::InvalidInput),
            "{path:?}: {result:?}"
        );
        assert!(fs::read_dir(root.path()).unwrap().next().is_none());
    }

    let path = root.path().join("data");
    #[cfg(unix)]
    let suffixes = ["/", "/."];
    #[cfg(windows)]
    let suffixes = ["/", "/.", "\\", "\\."];
    for suffix in suffixes {
        let mut raw = path.as_os_str().to_owned();
        raw.push(suffix);
        let result = create_private_dir(&raw);
        assert!(
            matches!(&result, Err(e) if e.kind() == ErrorKind::InvalidInput),
            "{raw:?}: {result:?}"
        );
        assert!(fs::read_dir(root.path()).unwrap().next().is_none());
    }
}

#[test]
fn creating_all_makes_every_missing_directory_private() {
    let root = tempdir().unwrap();
    let leaf = root.path().join("a/b/c");

    create_private_dir_all(&leaf).unwrap();
    for dir in leaf.ancestors().take(3) {
        check_private_dir(dir).unwrap();
        #[cfg(unix)]
        assert_eq!(mode(dir).unwrap(), 0o700, "{dir:?}");
    }

    create_private_dir_all(&leaf).unwrap();
}

// The umask and the working directory belong to the whole process, so another one is used.
#[cfg(unix)]
#[test]
fn creating_all_is_private_under_any_umask_and_takes_relative_paths() {
    const PROBE: &str = "KELSON_FS_UMASK_PROBE";
    const MARKER: &str = ".kelson-fs-umask-probe";
    const DONE: &str = "done";
    const NAME: &str =
        "directory::creating_all_is_private_under_any_umask_and_takes_relative_paths";

    // An inherited environment variable alone must not turn the parent into a child.
    if let Ok(mask) = env::var(PROBE)
        && Path::new(MARKER).try_exists().unwrap()
    {
        let (mask, plain) = match mask.as_str() {
            "0" => (Mode::empty(), 0o777),
            "022" => (Mode::from_bits_truncate(0o022), 0o755),
            "100" => (Mode::XUSR, 0o677),
            "200" => (Mode::WUSR, 0o577),
            "300" => (Mode::WUSR | Mode::XUSR, 0o477),
            _ => (Mode::RWXU, 0o077),
        };

        umask(mask);
        // Shows that the umask is in effect.
        fs::create_dir("plain").unwrap();
        assert_eq!(mode(Path::new("plain")).unwrap(), plain);
        fs::remove_dir("plain").unwrap();

        if mask == Mode::RWXU {
            // The directory is made and then cannot be opened, which is no success. Root can open
            // it.
            let made = create_private_dir_all("a");
            assert!(geteuid().is_root() || made.is_err(), "{made:?}");

            // Remove an unreadable directory from its parent before recursive cleanup.
            if Path::new("a").try_exists().unwrap() {
                fs::remove_dir("a").unwrap();
            }
        } else {
            create_private_dir_all("a/b/c").unwrap();
            for dir in ["a", "a/b", "a/b/c"] {
                assert_eq!(mode(Path::new(dir)).unwrap(), 0o700, "{dir}");
                fs::write(Path::new(dir).join("state"), b"private").unwrap();
            }

            for there in ["", ".", "..", "/", "a", "a/..", "./a/b"] {
                create_private_dir_all(there).unwrap();
            }

            // Linux passes the setgid bit of a parent on to a new directory, which keeps it.
            #[cfg(target_os = "linux")]
            {
                fs::create_dir("shared").unwrap();
                fs::set_permissions("shared", Permissions::from_mode(0o2700)).unwrap();
                assert_eq!(mode(Path::new("shared")).unwrap(), 0o2700);
                create_private_dir("shared/new").unwrap();
                assert_eq!(mode(Path::new("shared/new")).unwrap(), 0o2700);
            }
        }

        // Lets the marker be made under the last umask.
        umask(Mode::empty());
        File::create_new(DONE).unwrap();

        return;
    }

    for mask in ["0", "022", "100", "200", "300", "700"] {
        let dir = tempdir().unwrap();
        File::create_new(dir.path().join(MARKER)).unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", NAME])
            .current_dir(dir.path())
            .env(PROBE, mask)
            .status()
            .unwrap();

        assert!(status.success(), "umask {mask}");
        // A name that matches no test would also exit successfully.
        assert!(dir.path().join(DONE).is_file(), "the child did not run");
        dir.close().unwrap();
    }
}

#[test]
fn creating_all_leaves_what_is_there_as_it_is() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    create_private(&path, b"private").unwrap();
    // A mode that creation does not choose shows whether it was reset.
    #[cfg(unix)]
    fs::set_permissions(&dir, Permissions::from_mode(0o755)).unwrap();

    create_private_dir_all(&dir).unwrap();
    create_private_dir_all(dir.join("new/leaf")).unwrap();

    #[cfg(unix)]
    {
        assert_eq!(mode(&dir).unwrap(), 0o755);
        assert_eq!(mode(&dir.join("new")).unwrap(), 0o700);
    }

    assert_eq!(fs::read(&path).unwrap(), b"private");
}

#[cfg(unix)]
#[test]
fn creating_all_needs_no_listing_where_the_directory_is_there() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    create_private_dir(&path).unwrap();
    // Search permission alone: the parent cannot be opened.
    fs::set_permissions(&dir, Permissions::from_mode(0o100)).unwrap();

    let there = create_private_dir_all(&path);
    fs::set_permissions(&dir, Permissions::from_mode(0o500)).unwrap();
    let refused = create_private_dir_all(dir.join("new/leaf"));
    // Lets the temporary directory be removed.
    fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();

    there.unwrap();
    // Root can write where the mode says it cannot.
    if !geteuid().is_root() {
        assert_eq!(refused.unwrap_err().kind(), ErrorKind::PermissionDenied);
    }
}

#[test]
fn creating_all_reports_what_is_in_the_way() {
    let (_root, dir) = private_dir().unwrap();
    let file = dir.join("file");
    create_private(&file, b"private").unwrap();
    let kind = |path: PathBuf| create_private_dir_all(path).map_err(|e| e.kind());

    assert_eq!(kind(file.clone()), Err(ErrorKind::AlreadyExists));
    for below in ["sub", "sub/leaf", "sub/.."] {
        assert_eq!(
            kind(file.join(below)),
            Err(ErrorKind::NotADirectory),
            "{below}"
        );
    }

    assert_eq!(fs::read(&file).unwrap(), b"private");
}

#[test]
fn creating_all_rejects_reserved_names() {
    let root = tempdir().unwrap();
    for name in ["~x.KFS", "new/~x.KFS", "new/~x.KFS/", "~x.KFS/new"] {
        let error = create_private_dir_all(root.path().join(name)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput, "{name}");
        assert_eq!(refusal(&error), Some(Refusal::InvalidName), "{name}");
        assert!(
            fs::read_dir(root.path()).unwrap().next().is_none(),
            "{name}"
        );
    }

    // `create_private_dir` refuses such a name for a directory that is there too.
    fs::create_dir(root.path().join("~y.KFS")).unwrap();
    let error = create_private_dir_all(root.path().join("~y.KFS")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    // A reserved name further up is refused before its parent is made.
    let error = create_private_dir_all(root.path().join("none/~x.KFS/leaf")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    assert!(!root.path().join("none").exists());
}

#[test]
fn creating_all_keeps_the_parents_made_before_a_failure() {
    let root = tempdir().unwrap();
    let too_long = "n".repeat(256);
    assert!(create_private_dir_all(root.path().join("kept").join(too_long)).is_err());
    check_private_dir(root.path().join("kept")).unwrap();
    // Nothing is left of the directory that could not be made.
    let mut left = fs::read_dir(root.path().join("kept")).unwrap();
    assert!(left.next().is_none());
}

#[test]
fn creating_all_accepts_trailing_separators_and_dots() {
    let root = tempdir().unwrap();
    #[cfg(unix)]
    let suffixes = ["/", "/."];
    #[cfg(windows)]
    let suffixes = ["/", "/.", "\\", "\\."];
    for (number, suffix) in suffixes.into_iter().enumerate() {
        let leaf = root.path().join(format!("{number}/leaf"));
        let mut raw = leaf.as_os_str().to_owned();
        raw.push(suffix);
        create_private_dir_all(&raw).unwrap();
        check_private_dir(&leaf).unwrap();
    }

    create_private_dir_all(root.path().join("up/down/../side")).unwrap();
    check_private_dir(root.path().join("up/side")).unwrap();
    check_private_dir(root.path().join("up/down")).unwrap();
    create_private_dir_all(root.path().join("above/below/..")).unwrap();
    check_private_dir(root.path().join("above/below")).unwrap();

    // The system refuses such a path for its length, also where nothing is missing.
    #[cfg(unix)]
    {
        let endless = format!("x{}", "/..".repeat(100_000));
        assert!(create_private_dir_all(root.path().join(endless)).is_err());
        assert!(!root.path().join("x").exists());
    }
}

#[test]
fn creating_all_follows_a_link_to_a_directory() {
    let root = tempdir().unwrap();
    let target = root.path().join("target");
    create_private_dir(&target).unwrap();
    let link = root.path().join("link");
    link_dir(&link, &target);

    // The link is at the end, the parent and in the middle.
    for path in ["", "parent", "middle/leaf"] {
        create_private_dir_all(link.join(path)).unwrap();
    }

    for made in ["parent", "middle", "middle/leaf"] {
        check_private_dir(target.join(made)).unwrap();
        // The check of a directory lets others read it.
        #[cfg(unix)]
        assert_eq!(mode(&target.join(made)).unwrap(), 0o700, "{made}");
    }

    // The other functions still refuse the link.
    assert!(check_private_dir(&link).is_err());

    // A link that leads nowhere is in the way, as `std` reports it.
    let dangling = root.path().join("dangling");
    link_dir(&dangling, &root.path().join("nowhere"));
    for path in [dangling.clone(), dangling.join("leaf")] {
        let error = create_private_dir_all(&path).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{path:?}: {error}");
    }

    assert!(!root.path().join("nowhere").exists());
}

#[test]
fn callers_that_create_the_same_directories_together_all_succeed() {
    const CALLERS: usize = 8;
    const ROUNDS: usize = 100;

    // Makes the same directories one by one, taking those that another caller made.
    let one_by_one = |leaf: &Path| {
        let mut missing: Vec<_> = leaf.ancestors().take(4).collect();
        while let Some(dir) = missing.pop() {
            match create_private_dir(dir) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {},
                created => created?,
            }
        }

        Ok::<(), io::Error>(())
    };

    let root = tempdir().unwrap();
    for round in 0..ROUNDS {
        let leaf = root.path().join(format!("{round}/a/b/c"));
        let start = Barrier::new(CALLERS);
        thread::scope(|scope| {
            for _ in 0..CALLERS {
                scope.spawn(|| {
                    start.wait();
                    if round % 2 == 0 {
                        create_private_dir_all(&leaf).unwrap();
                    } else {
                        one_by_one(&leaf).unwrap();
                    }
                });
            }
        });

        for dir in leaf.ancestors().take(4) {
            check_private_dir(dir).unwrap();
            // Nothing else is left beside them.
            if dir != leaf {
                assert_eq!(fs::read_dir(dir).unwrap().count(), 1, "{dir:?}");
            }
        }
    }

    assert_eq!(fs::read_dir(root.path()).unwrap().count(), ROUNDS);
}

#[test]
fn a_private_file_is_not_a_private_directory() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    create_private(&path, b"private").unwrap();

    assert_eq!(
        check_private_dir(&path).unwrap_err().kind(),
        ErrorKind::NotADirectory
    );
}

// Returns the permission bits of `path`.
#[cfg(unix)]
fn mode(path: &Path) -> io::Result<u32> {
    Ok(path.metadata()?.mode() & 0o7777)
}

// Makes `link` lead to the directory `target`. A junction needs no privilege on Windows.
#[track_caller]
fn link_dir(link: &Path, target: &Path) {
    #[cfg(unix)]
    let made = symlink(target, link).is_ok();
    #[cfg(windows)]
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status()
        .is_ok_and(|status| status.success());

    assert!(made, "could not link {link:?} to {target:?}");
}
