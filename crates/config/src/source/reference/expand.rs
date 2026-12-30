use std::path::Path;

use super::{Rejection, file::Files, scan::scan};
use crate::{diagnostic::single_line_message, source::Environment};

const MAX_DEPTH: usize = 32;

// Replaces the references of one load.
pub struct References<'a> {
    variables: &'a Environment,
    files: Files<'a>,
}

impl<'a> References<'a> {
    // Relative file paths start at `directory`.
    pub fn new(variables: &'a Environment, directory: &'a Path) -> Self {
        Self {
            variables,
            files: Files::new(directory),
        }
    }

    pub fn expand(&mut self, text: &str) -> Result<String, Rejection> {
        self.expand_at(text, 0, true)
    }

    // `used` is false inside a default that nothing takes. Its forms are still checked, but no
    // variable or file is read.
    fn expand_at(&mut self, text: &str, depth: usize, used: bool) -> Result<String, Rejection> {
        scan(text, |body| self.replace(body, depth + 1, used))
    }

    // Returns what replaces `${body}`.
    fn replace(&mut self, body: &str, depth: usize, used: bool) -> Result<String, Rejection> {
        if depth > MAX_DEPTH {
            return Err("references nested too deeply".into());
        }

        let name_end = body
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(body.len());
        let (name, rest) = body.split_at(name_end);
        if name.is_empty() {
            return Err("invalid variable name".into());
        }

        // `file` is never a variable name, so that a slip such as `${file:-path}` cannot turn the
        // path itself into the value.
        if name == "file" {
            let path = rest
                .strip_prefix(':')
                .filter(|path| !path.starts_with(['-', '?']))
                .ok_or("file names a file reference; expected ${file:path}")?;

            self.file(path, depth, used)
        } else if rest.is_empty() {
            self.variable(name, used)
        } else if let Some(default) = rest.strip_prefix(":-") {
            self.variable_or(name, default, depth, used)
        } else if let Some(message) = rest.strip_prefix(":?") {
            self.required_variable(name, message, used)
        } else {
            Err(unknown_form(rest).into())
        }
    }

    fn file(&mut self, path: &str, depth: usize, used: bool) -> Result<String, Rejection> {
        // Only what the input writes counts, so other text stands in for each inner reference.
        // `${file:${DIR:-/run}/db}` keeps its default, and a variable's value can hold `:-`.
        let written = scan(path, |_| Ok("_".to_owned()))?;
        // File references reserve `:-` and `:?` so neither can be mistaken for part of the path.
        if written.contains(":-") || written.contains(":?") {
            return Err("a file reference takes no default or message".into());
        }

        let expanded = self.expand_at(path, depth, used)?;
        // An unused path expands to nothing, so only the written text shows that it is empty.
        if path.is_empty() || (used && expanded.is_empty()) {
            return Err("empty file path".into());
        }

        if !used {
            return Ok(String::new());
        }

        Ok(self.files.read(&expanded)?.to_owned())
    }

    fn variable(&self, name: &str, used: bool) -> Result<String, Rejection> {
        if !used {
            return Ok(String::new());
        }

        let value = self.lookup(name)?.ok_or("missing environment variable")?;

        Ok(value.to_owned())
    }

    fn variable_or(
        &mut self,
        name: &str,
        default: &str,
        depth: usize,
        used: bool,
    ) -> Result<String, Rejection> {
        let value = if used {
            self.lookup(name)?.filter(|value| !value.is_empty())
        } else {
            None
        };

        let default = self.expand_at(default, depth, used && value.is_none())?;

        Ok(value.map_or(default, str::to_owned))
    }

    fn required_variable(
        &self,
        name: &str,
        message: &str,
        used: bool,
    ) -> Result<String, Rejection> {
        // A reference in the message could put a secret into the error.
        let message = scan(message, |_| {
            Err("references are not supported in a :? message".into())
        })?;

        if !used {
            return Ok(String::new());
        }

        let value = self
            .lookup(name)?
            .filter(|value| !value.is_empty())
            .ok_or_else(|| Rejection {
                reason: "required environment variable is missing or empty",
                message: single_line_message(&message),
            })?;

        Ok(value.to_owned())
    }

    fn lookup(&self, name: &str) -> Result<Option<&'a str>, Rejection> {
        let Some(value) = self.variables.get(name) else {
            return Ok(None);
        };

        let text = value
            .to_str()
            .ok_or("expected UTF-8 environment variable")?;

        Ok(Some(text))
    }
}

// Says what is wrong with the text that follows a name.
fn unknown_form(rest: &str) -> &'static str {
    let operators = [":+", ":=", "-", "?", "+", "="];

    if operators.iter().any(|operator| rest.starts_with(operator)) {
        "unsupported reference operator; expected :- or :?"
    } else if rest.starts_with(':') {
        "unknown reference; expected ${NAME}, ${NAME:-default}, ${NAME:?message} or ${file:path}"
    } else {
        "invalid variable name"
    }
}
