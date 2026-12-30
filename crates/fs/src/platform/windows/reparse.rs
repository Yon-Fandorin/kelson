use std::{
    fs::Metadata,
    io::{self, ErrorKind},
    os::windows::fs::MetadataExt,
};

use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

use crate::refusal::{Refusal, refused_as};

pub fn reject_reparse(metadata: &Metadata) -> io::Result<()> {
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(refused_as(
            ErrorKind::InvalidInput,
            Refusal::ReparsePoint,
            "path and parent directory must not be reparse points",
        ));
    }

    Ok(())
}
