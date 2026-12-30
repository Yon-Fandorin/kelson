//! Sets the owner of a new document and preserves the owner and DACL on replacement.

use std::{ffi::OsStr, fs::File, io};

use windows_permissions::{
    constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Info},
    utilities::current_process_sid,
    wrappers::SetSecurityInfo,
};

use super::{
    Directory,
    security::{
        NEW_OWNER, apply_private, dacl_after_owner_check, matches_private, private_descriptor,
    },
};
use crate::{
    platform::OpenedFile,
    refusal::{Refusal, refused},
};

impl Directory {
    // An elevated token can default to the Administrators group. Set only the owner
    // of the staged file so that the process user can replace it on the next save.
    pub fn set_document_owner(staged: &mut File) -> io::Result<()> {
        let user = current_process_sid()?;

        SetSecurityInfo(
            staged,
            SE_FILE_OBJECT,
            Info::Owner,
            Some(&user),
            None,
            None,
            None,
        )
    }

    pub fn prepare_replacement(
        &self,
        source: &OpenedFile,
        _staged_name: &OsStr,
        file: &mut File,
    ) -> io::Result<()> {
        match_document(&source.file, file)
    }
}

fn match_document(source: &File, staged: &mut File) -> io::Result<()> {
    // Accept matching inherited permissions or a private file. Never discard a custom DACL.
    let existing = dacl_after_owner_check(
        source,
        (
            Refusal::Owner,
            "the document belongs to another user, and a replacement would change its owner; run \
             `icacls` on it with `/setowner <user>`, where <user> is the process user",
        ),
    )?;
    let expected = private_descriptor()?;
    if matches_private(&existing, &expected)? {
        apply_private(staged, &expected)?;

        return Ok(());
    }

    Directory::set_document_owner(staged)?;
    if existing != dacl_after_owner_check(staged, NEW_OWNER)? {
        return Err(refused(
            Refusal::Acl,
            "the document has a DACL that a replacement would not keep; check who its directory \
             lets in, because `icacls` with `/reset` gives the document the permissions of the \
             directory",
        ));
    }

    Ok(())
}
