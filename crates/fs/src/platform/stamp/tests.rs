use std::{
    io::{Seek, Write},
    time::{Duration, UNIX_EPOCH},
};

use tempfile::tempfile;

use super::FileStamp;

#[test]
fn a_stamp_tracks_the_open_file_independently_of_the_position() {
    let mut file = tempfile().unwrap();
    file.write_all(b"abc").unwrap();
    let before = FileStamp::of(&file).unwrap();
    assert_eq!(file.stream_position().unwrap(), 3);
    file.rewind().unwrap();
    assert_eq!(FileStamp::of(&file).unwrap(), before);

    #[cfg(unix)]
    assert_eq!(FileStamp::from(&file.metadata().unwrap()), before);

    file.set_len(4).unwrap();
    let longer = FileStamp::of(&file).unwrap();
    // On Unix, a new change time alone can make the stamps differ.
    assert_eq!(longer.len, 4);
    assert_ne!(before, longer);

    let modified = UNIX_EPOCH + Duration::from_secs(946_684_800);
    file.set_modified(modified).unwrap();
    let older = FileStamp::of(&file).unwrap();
    assert_ne!(longer.modified, older.modified);
    assert_ne!(longer, older);

    let other = tempfile().unwrap();
    other.set_len(4).unwrap();
    other.set_modified(modified).unwrap();
    let distinct = FileStamp::of(&other).unwrap();
    assert_ne!(distinct.id, older.id);
    assert_ne!(distinct, older);
}

#[cfg(windows)]
#[test]
fn restoring_the_modification_time_hides_a_same_length_rewrite() {
    let mut file = tempfile().unwrap();
    let modified = UNIX_EPOCH + Duration::from_secs(946_684_800);
    file.write_all(b"abc").unwrap();
    file.set_modified(modified).unwrap();
    let before = FileStamp::of(&file).unwrap();

    file.rewind().unwrap();
    file.write_all(b"xyz").unwrap();
    file.set_modified(modified).unwrap();
    assert_eq!(FileStamp::of(&file).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn changing_permissions_can_move_only_the_change_time() {
    use std::{
        fs::Permissions,
        os::unix::fs::{MetadataExt, PermissionsExt},
        thread,
        time::Instant,
    };

    let file = tempfile().unwrap();
    let before = file.metadata().unwrap();
    let started = Instant::now();
    loop {
        file.set_permissions(Permissions::from_mode(0o400)).unwrap();
        let after = file.metadata().unwrap();
        if (after.ctime(), after.ctime_nsec()) != (before.ctime(), before.ctime_nsec()) {
            assert_eq!(after.modified().unwrap(), before.modified().unwrap());
            assert_ne!(FileStamp::of(&file).unwrap(), FileStamp::from(&before));
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(1));
    }
}
