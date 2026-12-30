//! Retries checks and work when the file under a name changes.

use std::{
    fs::{File, Metadata},
    io::{self, ErrorKind},
};

use super::{OpenedFile, Target};
use crate::platform::Access;

// How many files one call opens under a name that keeps changing before it reports the failure of
// the last one.
const REPLACED_ATTEMPTS: usize = 64;

impl Target<'_> {
    // Opens the file and only checks that it is a regular file.
    pub fn open_existing(&self, access: Access) -> io::Result<OpenedFile> {
        let file = self.directory.open_file(self.name, access)?;

        OpenedFile::new(file)
    }

    // Opens the file and also checks its owner and permissions.
    pub fn open_private(&self, access: Access) -> io::Result<OpenedFile> {
        let open = || self.directory.open_file(self.name, access);
        let check = |opened: &OpenedFile| self.directory.check_private_file(opened);
        let (opened, ()) = self.use_current(open, check)?;

        Ok(opened)
    }

    // Opens the file when it exists and returns `None` when it is missing at open time, then
    // checks its owner and permissions.
    pub fn open_private_if_exists(&self, access: Access) -> io::Result<Option<OpenedFile>> {
        let check = |opened: &OpenedFile| self.directory.check_private_file(opened);
        let found = self.use_if_exists(access, check)?;

        Ok(found.map(|(opened, ())| opened))
    }

    // Opens the file, checks its owner and permissions, and passes it to `work`, all of it again
    // as `use_current` describes.
    pub fn with_private<T>(
        &self,
        access: Access,
        mut work: impl FnMut(&OpenedFile) -> io::Result<T>,
    ) -> io::Result<T> {
        let open = || self.directory.open_file(self.name, access);
        let checked_work = |opened: &OpenedFile| {
            self.directory.check_private_file(opened)?;

            work(opened)
        };

        self.use_current(open, checked_work).map(|(_, value)| value)
    }

    // Checks that the directory is private, then opens the sidecar, checks that the file is
    // private too, and returns its metadata if it has one link. Windows also accepts an inherited
    // DACL granting only the process user full access, and the Administrators group or SYSTEM as
    // owner besides the process user.
    pub fn sidecar_metadata(&self) -> io::Result<Metadata> {
        self.directory.check_private_dir()?;
        let open = || self.directory.open_file(self.name, Access::Read);
        let check = |opened: &OpenedFile| {
            self.directory.check_sidecar_file(opened)?;

            opened.single_link_metadata()
        };

        self.use_current(open, check).map(|(_, metadata)| metadata)
    }

    // Calls `use_current` and returns `None` if the file is missing at open time.
    fn use_if_exists<T>(
        &self,
        access: Access,
        work: impl FnMut(&OpenedFile) -> io::Result<T>,
    ) -> io::Result<Option<(OpenedFile, T)>> {
        // Only a missing entry at open time permits creation. `work` can also fail with NotFound.
        let mut missing = false;
        let open = || {
            self.directory
                .open_file(self.name, access)
                .inspect_err(|error| missing = error.kind() == ErrorKind::NotFound)
        };

        match self.use_current(open, work) {
            Err(_) if missing => Ok(None),
            result => result.map(Some),
        }
    }

    // Passes the file that `open` returns to `work`, and returns both when it succeeds. A failure
    // stands only if another attempt would look at the same file in the same state. After a
    // replacement or a removal it says nothing about the name, and a change of the file's status
    // alone can change what the checks see. Then `open` is called again and `work` starts over,
    // with every check, on whatever has the name.
    fn use_current<T>(
        &self,
        mut open: impl FnMut() -> io::Result<File>,
        mut work: impl FnMut(&OpenedFile) -> io::Result<T>,
    ) -> io::Result<(OpenedFile, T)> {
        let mut attempts = 1;
        loop {
            let opened = OpenedFile::new(open()?)?;
            let id = opened.id()?;
            let error = match work(&opened) {
                Ok(value) => return Ok((opened, value)),
                Err(error) => error,
            };

            // The file stays open until here, so no new file can take its numbers.
            if attempts == REPLACED_ATTEMPTS
                || !(self.names_another_file(id) || opened.status_changed())
            {
                return Err(error);
            }

            attempts += 1;
        }
    }

    // Returns whether the name refers to a file other than the one with `id`, or to none. A lookup
    // that fails otherwise counts as no change, so the caller reports the failure it already has.
    fn names_another_file(&self, id: (u64, u64)) -> bool {
        // A rename changes the file it replaces before the name moves, so a check can fail while
        // the name still leads to that file. Let such a rename finish before looking.
        self.directory.wait_for_rename();

        match self.directory.entry_id(self.name) {
            Ok(current) => current != id,
            Err(error) => error.kind() == ErrorKind::NotFound,
        }
    }
}

#[cfg(test)]
mod tests;
