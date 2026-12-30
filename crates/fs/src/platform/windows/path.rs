//! Checks Windows path components and reserved device names.

use std::{
    ffi::OsStr,
    io::{self, ErrorKind},
    path::{Component, Path, Prefix},
};

use super::super::target::invalid_file_name;
use crate::refusal::{Refusal, refused_as};

pub fn validate_path(path: &Path) -> io::Result<()> {
    let path_bytes = path.as_os_str().as_encoded_bytes();
    if path_bytes.contains(&0) || path_bytes.ends_with(b"\\") || path_bytes.ends_with(b"\\.") {
        return Err(invalid_file_name());
    }

    for component in path.components() {
        match component {
            Component::Prefix(prefix)
                if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) =>
            {
                return Err(refused_as(
                    ErrorKind::Unsupported,
                    Refusal::NotLocalDisk,
                    "expected a local disk path",
                ));
            },
            Component::Normal(name) => {
                let name_bytes = name.as_encoded_bytes();
                // A verbatim component can contain '/', which join would parse as a separator.
                if name_bytes.contains(&b'/') {
                    return Err(refused_as(
                        ErrorKind::InvalidInput,
                        Refusal::InvalidName,
                        "use backslashes in verbatim Windows paths",
                    ));
                }

                if name_bytes.contains(&b':')
                    || name_bytes.ends_with(b" ")
                    || name_bytes.ends_with(b".")
                {
                    return Err(refused_as(
                        ErrorKind::InvalidInput,
                        Refusal::InvalidName,
                        "Windows file names cannot contain a colon or end in a space or dot",
                    ));
                }
            },
            _ => {},
        }
    }

    Ok(())
}

// A resolved `\\?\` path would create a file under a device name that ordinary paths take for the
// device, so a held directory refuses such names, with or without an extension.
pub fn reject_device_name(name: &OsStr) -> io::Result<()> {
    let name = name.to_string_lossy();
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    let is_port = port.is_some_and(|number| {
        let mut digits = number.chars();

        matches!(
            (digits.next(), digits.next()),
            (Some('0'..='9' | '¹' | '²' | '³'), None)
        )
    });

    if is_port
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
    {
        return Err(refused_as(
            ErrorKind::InvalidInput,
            Refusal::InvalidName,
            "Windows reserves this file name for a device",
        ));
    }

    Ok(())
}
