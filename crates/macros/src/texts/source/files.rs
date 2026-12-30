//! Reads the files of one language and reports translations the folder layout excludes.

use std::{fs, path::Path};

use super::entry::{Entry, entries};
use crate::texts::{input::Input, problems::Problems};

// Error translations, whose keys are error codes and not texts. They get no variant.
const ERRORS: &str = "errors.ftl";

pub struct File {
    // Path from the package, such as `locales/en/app.ftl`.
    pub shown: String,
    // The content without a byte order mark.
    pub text: String,
    // Whether it is an `errors.ftl`.
    pub errors: bool,
    // The offsets of the line breaks in `text`.
    breaks: Vec<usize>,
}

impl File {
    fn new(shown: String, text: &str, errors: bool) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text).to_owned();
        let breaks = text
            .bytes()
            .enumerate()
            .filter(|&(_, byte)| byte == b'\n')
            .map(|(offset, _)| offset)
            .collect();

        Self {
            shown,
            text,
            errors,
            breaks,
        }
    }

    // Returns the line, counted from 1, of the byte at `offset`.
    pub fn line(&self, offset: usize) -> usize {
        1 + self.breaks.partition_point(|&at| at < offset)
    }
}

// Returns the path from the package of the error translations of the language `tag`, whether or
// not the file exists.
pub fn errors_file(input: &Input, tag: &str) -> String {
    let directory = input.directory.value();

    format!("{}/{tag}/{ERRORS}", directory.trim_end_matches('/'))
}

// Reads the translations of one language folder.
pub fn files(shown: &str, folder: &Path, problems: &mut Problems) -> Vec<File> {
    let entries = match entries(folder) {
        Ok(entries) => entries,
        Err(error) => {
            problems.push(format!("cannot read `{shown}`: {error}"));

            return Vec::new();
        },
    };

    let mut files = Vec::new();
    let mut found = false;
    for entry in entries {
        let path = format!("{shown}/{}", entry.name);
        if entry.path.is_dir() {
            found |= report_nested(shown, &path, &entry, problems);
            continue;
        }

        if !entry.looks_like_translation() {
            continue;
        }

        found = true;
        if !entry.is_translation() {
            problems.push(format!(
                "`{path}` is not read; rename it to `{shown}/{}`",
                entry.translation_name()
            ));
            continue;
        }

        match fs::read_to_string(&entry.path) {
            Ok(text) => files.push(File::new(path, &text, entry.name == ERRORS)),
            Err(error) => problems.push(format!("cannot read `{path}`: {error}")),
        }
    }

    if !found {
        problems.push(format!("`{shown}` has no `.ftl` file; add one"));
    }

    files
}

// Reports the translations below a folder of `language_folder`, since only the files beside that
// folder are read. Returns whether it has any. Only a link right in the folder of the language is
// followed, since a deeper one may lead back.
fn report_nested(
    language_folder: &str,
    shown: &str,
    folder: &Entry,
    problems: &mut Problems,
) -> bool {
    let mut found = false;
    for entry in entries(&folder.path).unwrap_or_default() {
        let path = format!("{shown}/{}", entry.name);
        if entry.path.is_dir() {
            if !folder.link && !entry.link {
                found |= report_nested(language_folder, &path, &entry, problems);
            }
        } else if entry.looks_like_translation() {
            problems.push(format!(
                "`{path}` is not read; move it into `{language_folder}`"
            ));
            found = true;
        }
    }

    found
}
