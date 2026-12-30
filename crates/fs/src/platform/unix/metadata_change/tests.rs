use std::os::unix::fs::chown;

use rustix::process::getgroups;
use tempfile::NamedTempFile;

use super::*;

// Only a new change time gives a read another try, so a new group must count as more than that.
#[test]
fn a_file_that_gets_another_group_is_not_in_the_same_state() {
    let file = NamedTempFile::new().unwrap();
    let before = file.as_file().metadata().unwrap();
    let Some(other) = getgroups()
        .unwrap()
        .into_iter()
        .map(|other| other.as_raw())
        .find(|&other| other != before.gid())
    else {
        eprintln!("skipping the group change check without a second group");
        return;
    };

    chown(file.path(), None, Some(other)).unwrap();
    let after = file.as_file().metadata().unwrap();

    assert!(!same_but_for_change_time(&before, &after).unwrap());
}
