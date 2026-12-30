use std::{fs::Metadata, io, os::unix::fs::MetadataExt};

pub fn unchanged(before: &Metadata, after: &Metadata) -> io::Result<bool> {
    Ok(same_but_for_change_time(before, after)? && change_time(before) == change_time(after))
}

// Returns whether the change time is all that differs. A link that came or went moves it, and so
// does a new ACL or extended attribute.
pub fn only_change_time_moved(before: &Metadata, after: &Metadata) -> io::Result<bool> {
    Ok(same_but_for_change_time(before, after)? && change_time(before) != change_time(after))
}

fn same_but_for_change_time(before: &Metadata, after: &Metadata) -> io::Result<bool> {
    Ok(before.len() == after.len()
        && before.modified()? == after.modified()?
        && before.uid() == after.uid()
        && before.gid() == after.gid()
        && before.mode() == after.mode())
}

pub fn change_time(metadata: &Metadata) -> (i64, i64) {
    (metadata.ctime(), metadata.ctime_nsec())
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests;
