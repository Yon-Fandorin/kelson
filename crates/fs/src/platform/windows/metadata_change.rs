use std::{fs::Metadata, io};

// The attributes are left out. They say nothing about the contents, and a rename clears them before
// its move and puts them back after it, also while a read is under way.
pub fn unchanged(before: &Metadata, after: &Metadata) -> io::Result<bool> {
    Ok(before.len() == after.len() && before.modified()? == after.modified()?)
}
