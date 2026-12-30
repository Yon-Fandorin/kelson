use figment::value::Dict;
use serde_saphyr::{NonFiniteFloatPolicy, Options, Spanned};

use super::{
    convert,
    error::{line_number, rejection},
    node::{Entries, Node},
};
use crate::{
    Diagnostic, diagnostic,
    source::{depth::MAX_KEY_DEPTH, lines::Lines},
};

// The levels of sequences and mappings that the parser reads. A debug build needs about 1.6 MiB
// of stack for this many, and more than the 2 MiB of a spawned thread for the parser's default
// of 64. The levels above `MAX_KEY_DEPTH` are room for what merge keys add.
const PARSER_DEPTH: usize = MAX_KEY_DEPTH + 8;

pub fn parse(text: &str, origin: &str) -> Result<(Dict, Lines), Diagnostic> {
    let (entries, start) = mapping(text, origin)?;
    let (values, mut lines) = convert::settings(entries, text, origin)?;
    lines.set_start(start);

    Ok((values, lines))
}

// Returns the entries of the document's mapping and the line where it starts. A file without a
// document has no entries and no line.
fn mapping(text: &str, origin: &str) -> Result<(Entries, Option<u32>), Diagnostic> {
    let file_error = |reason, line| {
        let mut error = diagnostic::new(origin, "", reason);
        error.line = line;

        error
    };

    // Empty and null documents are left out, so a `---` at the end of a file adds nothing.
    let mut documents: Vec<Spanned<Node>> =
        serde_saphyr::from_multiple_with_options(text, options()).map_err(|error| {
            let (reason, line) = rejection(&error, text);

            file_error(reason, line)
        })?;

    // Reading one of them would ignore the settings in the others.
    if let Some(second) = documents.get(1) {
        return Err(file_error(
            "expected one YAML document",
            line_number(second.defined),
        ));
    }

    let mapping = match documents.pop() {
        None => (Vec::new(), None),
        Some(Spanned {
            value: Node::Mapping(entries),
            defined,
            ..
        }) => (entries, line_number(defined)),
        Some(node) => {
            return Err(file_error(
                "expected a YAML mapping",
                line_number(node.defined),
            ));
        },
    };

    Ok(mapping)
}

// Keeps a value from changing without an error. Anchors, aliases and merge keys change none, so
// they are read.
fn options() -> Options {
    serde_saphyr::options! {
        // `no` and `on` stay text, as in YAML 1.2.
        strict_booleans: true,
        // `0755` stays text instead of reading as 755.
        leading_zero_numbers_as_strings: true,
        // `!vault x` fails instead of reading as `x`.
        reject_unsupported_tags: true,
        // Another dependency can turn on the `comments` feature of the parser, which limits
        // the comment lines in a row.
        emit_comments: false,
        // `.inf` and `.nan` read as `inf` and `nan` do in TOML. The `convert` module rejects a
        // number that overflows to infinity.
        non_finite_float_policy: NonFiniteFloatPolicy::PassThrough,
        // Only the location of an error is read, so it needs no copy of the input.
        with_snippet: false,
        // The limits on nodes and text bound what aliases expand to, so a file may use one anchor
        // any number of times. With the library defaults, a file of a few kilobytes can take
        // more than 100 MiB of memory.
        budget: serde_saphyr::budget! {
            enforce_alias_anchor_ratio: false,
            max_depth: PARSER_DEPTH,
            max_nodes: 100_000,
            max_total_scalar_bytes: 16 * 1024 * 1024,
        },
    }
}
