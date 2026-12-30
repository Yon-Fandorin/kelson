//! Parses language tags with BCP 47 extensions or private use.

use crate::tag::Tag;

// Parses a tag that may end in extensions or private use, such as `ko-KR-u-ca-gregory`, and
// leaves them out, because they do not change the language.
pub fn parse_with_extensions(tag: &str) -> Option<Tag> {
    let separators = ['-', '_'];
    // The first subtag of a single character starts them.
    let start = tag.match_indices(separators).find(|&(index, _)| {
        let subtag = tag[index + 1..].split(separators).next();

        subtag.is_some_and(|subtag| subtag.len() == 1)
    });

    let Some((end, _)) = start else {
        return Tag::parse(tag);
    };

    if !are_extensions(&tag[end + 1..]) {
        return None;
    }

    Tag::parse(&tag[..end])
}

// Returns whether `extensions` has the syntax of BCP 47: extensions, each a character that
// appears only once and subtags of two to eight characters, and then optionally private use, an
// `x` and subtags of one to eight.
fn are_extensions(extensions: &str) -> bool {
    let is_subtag = |subtag: &str, shortest: usize| {
        (shortest..=8).contains(&subtag.len())
            && subtag.bytes().all(|byte| byte.is_ascii_alphanumeric())
    };

    let mut subtags = extensions.split(['-', '_']).peekable();
    let mut singletons = Vec::new();
    while let Some(singleton) = subtags.next() {
        if singleton.len() != 1 || !is_subtag(singleton, 1) {
            return false;
        }

        // Private use runs to the end of the tag.
        if singleton.eq_ignore_ascii_case("x") {
            return subtags.peek().is_some() && subtags.all(|subtag| is_subtag(subtag, 1));
        }

        let singleton = singleton.to_ascii_lowercase();
        let mut count = 0;
        while subtags.next_if(|subtag| is_subtag(subtag, 2)).is_some() {
            count += 1;
        }

        if count == 0 || singletons.contains(&singleton) {
            return false;
        }

        singletons.push(singleton);
    }

    true
}
