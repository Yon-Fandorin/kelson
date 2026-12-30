//! Checks and sets the owner and DACL of private files and directories.

use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, ErrorKind},
};

use windows_permissions::{
    LocalBox, SecurityDescriptor,
    constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Info},
    utilities::current_process_sid,
    wrappers::{
        ConvertSecurityDescriptorToStringSecurityDescriptor, ConvertSidToStringSid,
        GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, GetSecurityInfo, SetSecurityInfo,
    },
};

use super::Directory;
use crate::{
    platform::OpenedFile,
    refusal::{Refusal, refused},
};

const ADMINISTRATORS: &str = "S-1-5-32-544";

const LOCAL_SYSTEM: &str = "S-1-5-18";

// What the two checks of one kind of path say when they refuse it.
#[derive(Clone, Copy)]
struct Refusals {
    owner: (Refusal, &'static str),
    dacl: (Refusal, &'static str),
}

// No command here may let another account in, also not before the next one runs. `/reset` could,
// because it brings in what the parent directory grants. So could `/remove`, which drops a denial
// that may be all that keeps a member of a granted group out.
const DIRECTORY: Refusals = Refusals {
    owner: (
        Refusal::Owner,
        "the private directory belongs to another user; run `icacls` on it with `/setowner \
         <user>`, where <user> is the process user",
    ),
    dacl: (
        Refusal::Acl,
        "the DACL of the private directory does not grant access to the process user alone; run \
         `icacls` on it with `/inheritance:r /grant:r <user>:(OI)(CI)F`, then with `/remove:g` for \
         every other account it still lists, and last with `/remove:d` for those still listed, \
         where <user> is the process user",
    ),
};

const FILE: Refusals = Refusals {
    owner: (
        Refusal::Owner,
        "the private file belongs to another user; run `icacls` on it with `/setowner <user>`, \
         where <user> is the process user",
    ),
    dacl: (
        Refusal::Acl,
        "the DACL of the private file does not grant access to the process user alone; run \
         `icacls` on it with `/inheritance:r /grant:r <user>:F`, then with `/remove:g` for every \
         other account it still lists, and last with `/remove:d` for those still listed, where \
         <user> is the process user",
    ),
};

// A new file or directory that did not keep what was just set on it.
const NEW: Refusals = Refusals {
    owner: (
        Refusal::FileSystem,
        "the new path did not keep the process user as its owner; use a file system that keeps \
         Windows permissions",
    ),
    dacl: (
        Refusal::FileSystem,
        "the new path did not keep its protected DACL; use a file system that keeps Windows \
         permissions",
    ),
};

pub const NEW_OWNER: (Refusal, &str) = NEW.owner;

const SIDECAR_OWNER: &str = "the sidecar belongs to another user; run `icacls` on it with \
                             `/setowner <user>`, where <user> is the process user";

impl Directory {
    pub fn check_private_file(&self, opened: &OpenedFile) -> io::Result<()> {
        check_owner_and_dacl(&opened.file, &*private_descriptor()?, FILE)
    }

    // Checks a sidecar, which another library makes. It can inherit the DACL of its directory and
    // belong to the default owner of the token.
    pub fn check_sidecar_file(&self, opened: &OpenedFile) -> io::Result<()> {
        check_sidecar(&opened.file)
    }

    pub fn make_private(&self, _name: &OsStr, file: &mut File) -> io::Result<()> {
        apply_private(file, &*private_descriptor()?)
    }
}

fn check_sidecar(file: &File) -> io::Result<()> {
    let security = GetSecurityInfo(file, SE_FILE_OBJECT, Info::Owner | Info::Dacl)?;
    // Another program creates sidecars with its token's default owner, which can be the
    // Administrators group for an elevated administrator. OpenSSH also accepts these three
    // owners for private files. The DACL check below still requires a DACL that grants access
    // only to the process user.
    let owner = GetSecurityDescriptorOwner(&security)?
        .ok_or_else(|| refused(Refusal::Owner, SIDECAR_OWNER))?;
    let accepted = [
        current_process_sid()?,
        ADMINISTRATORS.parse()?,
        LOCAL_SYSTEM.parse()?,
    ];
    if !accepted.iter().any(|sid| &**sid == owner) {
        return Err(refused(Refusal::Owner, SIDECAR_OWNER));
    }

    let actual = dacl(&security)?;
    // Windows can mark the DACL as auto-inherited and the individual ACE as inherited.
    // Normalize just these flags before comparing the complete grant to the process user.
    let normalized = actual
        .to_str()
        .ok_or(ErrorKind::InvalidData)?
        .replacen("D:AI(", "D:(", 1)
        .replacen("D:(", "D:P(", 1)
        .replacen("(A;ID;", "(A;;", 1);

    check_private(OsStr::new(&normalized), &*private_descriptor()?, FILE.dacl)
}

pub fn make_private_dir(dir: &mut File) -> io::Result<()> {
    apply_private(dir, &*directory_descriptor()?)
}

pub fn check_private_dir(dir: &File) -> io::Result<()> {
    check_owner_and_dacl(dir, &*directory_descriptor()?, DIRECTORY)
}

pub fn private_descriptor() -> io::Result<LocalBox<SecurityDescriptor>> {
    let sid = ConvertSidToStringSid(&*current_process_sid()?)?;
    let sid = sid.to_str().ok_or(ErrorKind::InvalidData)?;

    format!("O:{sid}D:P(A;;FA;;;{sid})").parse()
}

fn directory_descriptor() -> io::Result<LocalBox<SecurityDescriptor>> {
    let sid = ConvertSidToStringSid(&*current_process_sid()?)?;
    let sid = sid.to_str().ok_or(ErrorKind::InvalidData)?;

    format!("O:{sid}D:P(A;OICI;FA;;;{sid})").parse()
}

pub fn apply_private(file: &mut File, expected: &SecurityDescriptor) -> io::Result<()> {
    let acl = GetSecurityDescriptorDacl(expected)?
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "private descriptor has no DACL"))?;
    SetSecurityInfo(
        file,
        SE_FILE_OBJECT,
        Info::Owner | Info::Dacl | Info::ProtectedDacl,
        GetSecurityDescriptorOwner(expected)?,
        None,
        Some(acl),
        None,
    )?;

    check_owner_and_dacl(file, expected, NEW)
}

fn check_owner_and_dacl(
    file: &File,
    expected: &SecurityDescriptor,
    refusals: Refusals,
) -> io::Result<()> {
    let actual = dacl_after_owner_check(file, refusals.owner)?;

    check_private(&actual, expected, refusals.dacl)
}

pub fn dacl_after_owner_check(
    file: &File,
    (reason, message): (Refusal, &'static str),
) -> io::Result<OsString> {
    let security = GetSecurityInfo(file, SE_FILE_OBJECT, Info::Owner | Info::Dacl)?;
    let user = current_process_sid()?;
    if GetSecurityDescriptorOwner(&security)? != Some(&*user) {
        return Err(refused(reason, message));
    }

    dacl(&security)
}

fn dacl(security: &SecurityDescriptor) -> io::Result<OsString> {
    ConvertSecurityDescriptorToStringSecurityDescriptor(security, Info::Dacl)
}

fn check_private(
    actual: &OsStr,
    expected: &SecurityDescriptor,
    (reason, message): (Refusal, &'static str),
) -> io::Result<()> {
    if !matches_private(actual, expected)? {
        return Err(refused(reason, message));
    }

    Ok(())
}

pub fn matches_private(actual: &OsStr, expected: &SecurityDescriptor) -> io::Result<bool> {
    // Windows can mark a protected DACL as already processed for automatic inheritance.
    let normalized = actual
        .to_str()
        .ok_or(ErrorKind::InvalidData)?
        .replacen("D:PAI(", "D:P(", 1);

    Ok(OsStr::new(&normalized) == dacl(expected)?)
}
