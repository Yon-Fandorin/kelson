//! Prepares a temporary file with the required permissions and cleans up its name.

use std::{
    ffi::OsString,
    fs::File,
    io::{self, Write},
};

use super::error::WriteError;
#[cfg(unix)]
use crate::platform::apply_permissions;
use crate::platform::{Access, Directory, Target, make_staged};

// The publication mode used by an atomic write.
pub enum Publication {
    // Creates or replaces a private file.
    Private,
    // Creates a private file only when the name is free.
    Create,
    // Creates a document with default permissions only when the name is free.
    CreateDocument,
    // Replaces an existing document while preserving its permissions.
    Preserve,
}

pub struct Staged<'a> {
    directory: &'a Directory,
    pub name: OsString,
    remove_on_drop: bool,
}

pub fn stage<'a>(
    target: &'a Target<'_>,
    bytes: &[u8],
    publication: &Publication,
) -> io::Result<Staged<'a>> {
    let source = match publication {
        Publication::Private => {
            target.open_private_if_exists(Access::Read)?;

            None
        },
        Publication::Create | Publication::CreateDocument => None,
        Publication::Preserve => Some(target.open_existing(Access::Read)?),
    };

    #[cfg(target_os = "macos")]
    let document_acl = source
        .as_ref()
        .map(|source| {
            target
                .directory
                .read_acl(Some(target.name), &source.metadata)
        })
        .transpose()?;

    let (staged, mut file) = Staged::create(&target.directory, publication)?;
    if let Some(source) = &source {
        target
            .directory
            .prepare_replacement(source, &staged.name, &mut file)?;
    } else if matches!(publication, Publication::CreateDocument) {
        #[cfg(windows)]
        Directory::set_document_owner(&mut file)?;
    } else {
        target.directory.make_private(&staged.name, &mut file)?;
    }

    file.write_all(bytes)?;

    // Only a complete replacement can be opened to the original document's other readers.
    #[cfg(target_os = "macos")]
    if let Some(entries) = &document_acl {
        target
            .directory
            .write_acl(&staged.name, &file.metadata()?, entries)?;
    }

    #[cfg(unix)]
    if let Some(source) = &source {
        apply_permissions(
            &file,
            source.metadata.permissions(),
            Some((&source.file, &source.metadata)),
        )?;
    }

    file.sync_all()?;

    Ok(staged)
}

impl<'a> Staged<'a> {
    fn create(directory: &'a Directory, publication: &Publication) -> io::Result<(Self, File)> {
        // Only the open directory owns cleanup.
        let (name, file) = make_staged(directory.name_base(), |name| {
            if matches!(publication, Publication::CreateDocument) {
                directory.create_document(name)
            } else {
                directory.create(name)
            }
        })?;

        let staged = Self {
            directory,
            name,
            remove_on_drop: true,
        };

        Ok((staged, file))
    }

    // Removes the temporary name if the publication left it as a second name of the file, which
    // `linked` tells, and syncs the directory.
    pub fn finish(
        mut self,
        linked: bool,
        sync: impl FnOnce(&Directory) -> io::Result<()>,
    ) -> Result<(), WriteError> {
        let directory = self.directory;
        let removed = if linked {
            directory.remove(&self.name)
        } else {
            Ok(())
        };

        // Let Drop retry a failed unlink before syncing the published directory entry.
        self.remove_on_drop = removed.is_err();
        drop(self);

        let synced = sync(directory);

        removed.and(synced).map_err(WriteError::AfterPublish)
    }
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        if self.remove_on_drop {
            let removed = self.directory.remove(&self.name);
            // An ACL that the file got from its directory or its document can deny removing it.
            #[cfg(target_os = "macos")]
            let removed = removed.or_else(|_| self.directory.remove_despite_acl(&self.name));
            // A file that stays behind is a leftover like any other.
            let _ = removed;
        }
    }
}

#[cfg(test)]
mod tests;
