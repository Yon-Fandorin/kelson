#[cfg(any(target_os = "linux", windows))]
use std::ffi::OsString;
use std::{
    fs,
    io::{self, ErrorKind},
};

use kelson_fs::PrivateDir;

use super::support::{listed, names, open_results, state, unpublished};

#[test]
fn only_the_full_listing_includes_temporary_files_and_directories() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    fs::write(path.join("~LEFT.KFS"), "partial").unwrap();
    fs::create_dir(path.join("~dir.kFs")).unwrap();
    assert!(dir.names().unwrap().next().is_none());

    dir.write_private("state.KFS", "1").unwrap();
    dir.create_private_dir("~dir").unwrap();
    assert_eq!(listed(&dir).unwrap(), ["state.KFS", "~dir"]);
    let mut all = dir
        .names_with_leftovers()
        .unwrap()
        .collect::<io::Result<Vec<_>>>()
        .unwrap();
    all.sort();
    assert_eq!(all, names(&path).unwrap());
}

#[test]
fn each_listing_starts_over() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    assert!(listed(&dir).unwrap().is_empty());

    dir.write_private("a", "1").unwrap();
    dir.create_private_dir("sub").unwrap();
    for _ in 0..2 {
        assert_eq!(listed(&dir).unwrap(), ["a", "sub"]);
    }

    // One read of the directory returns fewer entries than this.
    let many: Vec<_> = (0..3000)
        .map(|number| format!("entry-{number:04}"))
        .collect();
    for name in &many {
        fs::write(path.join(name), "").unwrap();
    }

    // An unfinished listing must not advance a second one.
    let mut partial = dir.names().unwrap();
    let first = partial.next().unwrap().unwrap();

    let all = listed(&dir).unwrap();
    assert!(all.contains(&first));
    assert_eq!(all.len(), many.len() + 2);
    assert!(
        many.iter()
            .all(|name| all.iter().any(|listed| listed == name.as_str()))
    );
}

#[test]
fn the_longest_names_work_and_a_longer_one_is_refused() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let [file, renamed, sub] = ["a", "b", "c"].map(|letter| letter.repeat(255));

    dir.write_private(&file, "1").unwrap();
    dir.rename_new(&file, &renamed).unwrap();
    dir.create_private_dir(&sub).unwrap();
    let inner = dir.open_dir(&sub).unwrap();
    inner.write_private(&file, "2").unwrap();
    assert_eq!(listed(&inner).unwrap(), [file.as_str()]);
    assert_eq!(dir.read_private_snapshot(&renamed, 1).unwrap().1, b"1");
    assert_eq!(listed(&dir).unwrap(), [renamed.as_str(), sub.as_str()]);

    let longer = "d".repeat(256);
    for error in [
        dir.write_private(&longer, "1")
            .map_err(unpublished)
            .unwrap_err(),
        dir.rename_new(&renamed, &longer)
            .map_err(unpublished)
            .unwrap_err(),
        dir.create_private_dir(&longer).unwrap_err(),
        dir.open_dir(&longer).unwrap_err(),
        dir.read_private_snapshot(&longer, 1).unwrap_err(),
    ] {
        assert!(
            !matches!(error.kind(), ErrorKind::NotFound | ErrorKind::AlreadyExists),
            "{error}"
        );
    }

    assert_eq!(listed(&dir).unwrap(), [renamed.as_str(), sub.as_str()]);
}

// macOS file systems refuse such names.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn a_name_that_is_not_utf_8_is_kept_as_it_is() {
    #[cfg(unix)]
    let odd = |end: u8| {
        use std::os::unix::ffi::OsStringExt;

        OsString::from_vec(vec![b'a', 0xff, end])
    };

    // NTFS can store an unpaired surrogate, which UTF-8 cannot encode.
    #[cfg(windows)]
    let odd = |end: u8| {
        use std::os::windows::ffi::OsStringExt;

        OsString::from_wide(&[u16::from(b'a'), 0xd800, u16::from(end)])
    };

    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let [file, renamed, sub] = [odd(b'1'), odd(b'2'), odd(b'3')];

    dir.write_private(&file, "1").unwrap();
    assert_eq!(listed(&dir).unwrap(), [file.as_os_str()]);
    dir.rename_new(&file, &renamed).unwrap();
    dir.create_private_dir(&sub).unwrap();
    dir.open_dir(&sub)
        .unwrap()
        .write_private(&file, "2")
        .unwrap();
    assert_eq!(dir.read_private_snapshot(&renamed, 1).unwrap().1, b"1");
    assert_eq!(listed(&dir).unwrap(), [renamed, sub]);
}

#[test]
fn only_one_file_name_is_accepted() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let absolute = path.join("a");

    for name in [
        "",
        ".",
        "..",
        "a/",
        "./a",
        "a/b",
        "../a",
        "a/.",
        absolute.to_str().unwrap(),
    ] {
        assert_invalid_name(&dir, name);
    }

    assert!(names(&path).unwrap().is_empty());
}

#[cfg(windows)]
#[test]
fn names_that_windows_treats_specially_are_refused() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();

    for name in [
        "CON",
        "con",
        "PRN",
        "AUX",
        "aux.txt",
        "NUL",
        "nul.json",
        "NUL .txt",
        "conin$",
        "CONOUT$.log",
        "COM0",
        "COM1",
        "com9.tar.gz",
        "COM¹",
        "LPT0",
        "LPT9",
        "lpt³",
        "a\\b",
        "C:a",
        "a:b",
        "a.",
        "a ",
    ] {
        assert_invalid_name(&dir, name);
    }

    assert!(names(&path).unwrap().is_empty());

    for name in ["console", "nulls.txt", "COM", "COM10", "LPT1a", "a.con"] {
        dir.write_private(name, "1").unwrap();
        assert_eq!(dir.read_private(name, 1).unwrap(), b"1", "{name}");
        dir.remove_file(name).unwrap();
    }
}

#[track_caller]
fn assert_invalid_name(dir: &PrivateDir, name: &str) {
    for result in open_results(dir, name).into_iter().chain([
        dir.remove_file(name),
        dir.remove_file_if_exists(name).map(drop),
    ]) {
        assert!(
            matches!(&result, Err(error) if error.kind() == ErrorKind::InvalidInput),
            "{name:?}: {result:?}"
        );
    }
}
