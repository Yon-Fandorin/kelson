//! Names one entry of a directory, makes temporary names, and opens files with their checks,
//! starting over when a file is replaced.

mod checked;
mod entry;
mod opened;
mod staging;

#[cfg(windows)]
pub use self::entry::invalid_file_name;
pub use self::{
    entry::{Target, directory_itself},
    opened::OpenedFile,
    staging::{is_reserved_name, make_staged, reject_reserved},
};
