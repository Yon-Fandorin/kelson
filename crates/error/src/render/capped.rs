use std::fmt::{self, Write as _};

use crate::Error;

// Longest message of a report event in UTF-8 bytes, before `TRUNCATED`. An
// error's contexts and causes hold whatever the application put there.
const MAX_MESSAGE: usize = 8 * 1024;

// Appended to a message that was cut at `MAX_MESSAGE`.
const TRUNCATED: &str = " (truncated)";

// The `{:#}` text of an error, cut at `MAX_MESSAGE` bytes on a character
// boundary and then marked with `TRUNCATED`.
pub struct Capped<'a>(pub &'a Error);

impl fmt::Display for Capped<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut limited = Limited {
            out: f,
            left: MAX_MESSAGE,
            cut: false,
        };
        let written = write!(limited, "{:#}", self.0);
        let cut = limited.cut;
        if cut {
            return f.write_str(TRUNCATED);
        }

        written
    }
}

// Passes text through until `left` bytes are used up, then fails so the
// formatting stops.
struct Limited<'a, 'b> {
    out: &'a mut fmt::Formatter<'b>,
    left: usize,
    cut: bool,
}

impl fmt::Write for Limited<'_, '_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if text.len() <= self.left {
            self.left -= text.len();

            return self.out.write_str(text);
        }

        let mut end = self.left;
        while !text.is_char_boundary(end) {
            end -= 1;
        }

        self.out.write_str(&text[..end])?;
        self.left = 0;
        self.cut = true;

        Err(fmt::Error)
    }
}
