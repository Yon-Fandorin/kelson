use serde_saphyr::{
    Error, ExternalMessageSource, Location, budget::BudgetBreach, granit_parser::ErrorKind,
};

pub const TOO_DEEP: &str = "YAML nested too deeply";

pub const DUPLICATE_KEY: &str = "duplicate key";

const TAB_INDENTATION: &str = "YAML does not allow tabs for indentation";

pub fn line_number(location: Location) -> Option<u32> {
    u32::try_from(location.line()).ok()
}

// Gives the reason and line of an error of the library. Its message can quote the input, so
// only its kind and its place are read.
pub fn rejection(error: &Error, text: &str) -> (&'static str, Option<u32>) {
    let line = error.location().and_then(line_number);
    let reason = match error.original_error() {
        Error::UnsupportedTag { .. } | Error::TaggedScalarCannotDeserializeIntoString { .. } => {
            "unsupported YAML tag"
        },
        Error::DuplicateMappingKey { .. } => DUPLICATE_KEY,
        Error::Budget {
            breach: BudgetBreach::Depth { .. },
            ..
        } => TOO_DEEP,
        Error::Budget { .. }
        | Error::AliasReplayCounterOverflow { .. }
        | Error::AliasReplayLimitExceeded { .. }
        | Error::AliasExpansionLimitExceeded { .. }
        | Error::AliasReplayStackDepthExceeded { .. } => "YAML exceeds the reader's limits",
        Error::ExternalMessage { source, .. } => match source.as_ref() {
            ExternalMessageSource::Parser(error) => match error.kind() {
                ErrorKind::RecursionLimitExceeded => TOO_DEEP,
                // The parser places this one where the plain value above the tab starts.
                ErrorKind::TabInPlainScalar => {
                    let tab = line.and_then(|start| tab_line(text, start));

                    return (TAB_INDENTATION, tab.or(line));
                },
                ErrorKind::TabInBlockIndentation
                | ErrorKind::TabInIndentation
                | ErrorKind::TabAtBlockScalarStart
                | ErrorKind::TabNotAllowed => TAB_INDENTATION,
                _ => "invalid YAML",
            },
            _ => "invalid YAML",
        },
        _ => "invalid YAML",
    };

    (reason, line)
}

// Returns the first line below `start` that has content and a tab in its indentation.
fn tab_line(text: &str, start: u32) -> Option<u32> {
    let skipped = usize::try_from(start).ok()?;
    let position = text.split('\n').skip(skipped).position(|line| {
        let content = line.trim_start();
        let indentation = &line[..line.len() - content.len()];

        indentation.contains('\t') && !content.is_empty() && !content.starts_with('#')
    })?;

    u32::try_from(position)
        .ok()?
        .checked_add(start)?
        .checked_add(1)
}
