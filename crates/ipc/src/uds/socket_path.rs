use std::{
    fs, io,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
};

// The name of a bound socket, removed on drop only while it is still the same file.
#[derive(Debug)]
pub struct SocketPath {
    name: PathBuf,
    device: u64,
    inode: u64,
    armed: bool,
}

impl SocketPath {
    pub fn capture(name: &Path, metadata: &fs::Metadata) -> Self {
        Self {
            name: name.to_owned(),
            device: metadata.dev(),
            inode: metadata.ino(),
            armed: true,
        }
    }

    pub fn remove(mut self) -> io::Result<()> {
        self.armed = false;

        self.unlink()
    }

    fn unlink(&self) -> io::Result<()> {
        let metadata = match fs::symlink_metadata(&self.name) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            result => result?,
        };

        if !metadata.file_type().is_socket()
            || metadata.dev() != self.device
            || metadata.ino() != self.inode
        {
            return Err(io::Error::other("socket path was replaced"));
        }

        fs::remove_file(&self.name)
    }
}

impl Drop for SocketPath {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.unlink();
        }
    }
}
