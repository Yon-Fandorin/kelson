//! Lists visible directory entries in name order and identifies translation files.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    // Whether it is a symbolic link.
    pub link: bool,
}

impl Entry {
    pub fn is_translation(&self) -> bool {
        self.path
            .extension()
            .is_some_and(|extension| extension == "ftl")
    }

    // Returns whether its name ends in `.ftl`, in any case.
    pub fn looks_like_translation(&self) -> bool {
        self.path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("ftl"))
    }

    // Returns its name with the extension that is read.
    pub fn translation_name(&self) -> String {
        Path::new(&self.name)
            .with_extension("ftl")
            .display()
            .to_string()
    }
}

// Returns the visible entries of `folder`, sorted by name.
pub fn entries(folder: &Path) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        // A name that is not UTF-8 cannot be a language tag or be written in `include_str!`.
        let name = entry
            .file_name()
            .into_string()
            .map_err(|name| io::Error::other(format!("{} is not UTF-8", name.display())))?;
        // Editors and file managers leave hidden files, such as `.#app.ftl`.
        if !name.starts_with('.') {
            let link = entry.file_type()?.is_symlink();
            let path = entry.path();
            entries.push(Entry { name, path, link });
        }
    }

    entries.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(entries)
}
