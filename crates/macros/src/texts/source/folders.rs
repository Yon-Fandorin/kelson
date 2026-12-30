//! Matches language folders to the list in `texts!` before reading their files.

use std::path::Path;

use super::{
    entry::{Entry, entries},
    files::{File, files},
};
use crate::texts::{
    input::{Input, Listed},
    problems::Problems,
    tag::usual_spelling,
};

// Returns the files of each listed language, in the order of `input.languages`.
pub fn read(manifest: &Path, input: &Input, problems: &mut Problems) -> Vec<Vec<File>> {
    let directory = input.directory.value();
    let directory = directory.trim_end_matches('/');
    let root = manifest.join(directory);

    let folders = match entries(&root) {
        Ok(entries) => entries,
        Err(error) => {
            problems.push(format!(
                "cannot read `{directory}`: {error}; create it with a folder for each language, \
                 such as `{directory}/{}/`",
                input.languages[0].tag.value()
            ));

            return input.languages.iter().map(|_| Vec::new()).collect();
        },
    };

    check_folders(directory, &folders, &input.languages, problems);

    input
        .languages
        .iter()
        .map(|listed| {
            let tag = listed.tag.value();
            let folder = folders
                .iter()
                .find(|entry| entry.name == tag && entry.path.is_dir());

            match folder {
                Some(folder) => files(&format!("{directory}/{tag}"), &folder.path, problems),
                None => {
                    // A folder under another spelling already has a message that names it.
                    let misspelled = folders.iter().any(|entry| {
                        usual_spelling(&entry.name).is_some_and(|name| name == tag)
                            && entry.path.is_dir()
                    });

                    if !misspelled {
                        problems.push(format!(
                            "there is no `{directory}/{tag}` folder; create it with a `.ftl` \
                             file, or remove \"{tag}\" from the list"
                        ));
                    }

                    Vec::new()
                },
            }
        })
        .collect()
}

// Reports folders that no listed language reads, and files outside a language folder.
fn check_folders(directory: &str, folders: &[Entry], listed: &[Listed], problems: &mut Problems) {
    for entry in folders {
        let name = &entry.name;
        if !entry.path.is_dir() {
            if entry.looks_like_translation() {
                problems.push(format!(
                    "`{directory}/{name}` is outside a language folder; move it to \
                     `{directory}/{}/{}`",
                    listed[0].tag.value(),
                    entry.translation_name()
                ));
            }

            continue;
        }

        if listed.iter().any(|listed| listed.tag.value() == *name) {
            continue;
        }

        let usual = usual_spelling(name);
        let spelled = listed
            .iter()
            .map(|listed| listed.tag.value())
            .find(|tag| usual.as_ref() == Some(tag));
        if let Some(tag) = spelled {
            problems.push(format!("rename `{directory}/{name}` to `{tag}`"));
            continue;
        }

        // No language code is longer than three letters, so such a folder is something else.
        let language = usual.filter(|tag| {
            tag.split('-')
                .next()
                .is_some_and(|primary| primary.len() <= 3)
        });

        match language {
            Some(tag) => problems.push(format!(
                "`{directory}/{name}` is not in the language list; add \"{tag}\" or move the folder \
                 out of `{directory}`"
            )),
            None => problems.push(format!(
                "`{directory}/{name}` is not a language folder; move it out of `{directory}`"
            )),
        }
    }
}
