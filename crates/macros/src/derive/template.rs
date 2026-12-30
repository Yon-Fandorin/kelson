//! Parses the message templates in `#[error(..)]`.

// Target of a `{..}` placeholder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    // Named field, as in `{order_id}`.
    Named(String),
    // Tuple field, as in `{0}`.
    Index(usize),
}

// One placeholder in a template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder {
    pub target: Target,
    // The format spec after `:`, such as `?` or `>3`.
    spec: String,
}

impl Placeholder {
    // Parses the text between the braces.
    fn parse(inner: &str) -> Result<Self, String> {
        let (raw_name, spec) = inner.split_once(':').unwrap_or((inner, ""));

        // A fill character can itself be `$` or `*`. Other occurrences
        // would let format! use arguments outside the field lookup.
        let options = spec
            .strip_prefix(['$', '*'])
            .filter(|rest| rest.starts_with(['<', '^', '>']))
            .unwrap_or(spec);
        if options.contains(['$', '*']) {
            return Err(format!(
                "`{{{inner}}}`: use numeric literals for width and precision"
            ));
        }

        let trimmed_name = raw_name.trim();
        let name = trimmed_name.strip_prefix("r#").unwrap_or(trimmed_name);
        let target = if name.is_empty() {
            return Err("`{}` has no name. Write a field name such as `{order_id}`".into());
        } else if let Ok(index) = name.parse::<usize>() {
            Target::Index(index)
        } else if let Some(name) = parse_field_name(name) {
            Target::Named(name)
        } else {
            return Err(format!(
                "`{{{inner}}}`: only field names, tuple indexes, and format specs are \
                 supported"
            ));
        };

        Ok(Self {
            target,
            spec: spec.to_owned(),
        })
    }

    // Only `Display` uses the path display adapter. A fill character cannot end a valid
    // format specifier, so `x>4` still selects `Display`.
    pub fn is_display(&self) -> bool {
        !self
            .spec
            .trim_end()
            .ends_with(['?', 'p', 'b', 'o', 'x', 'X', 'e', 'E'])
    }

    // Returns whether the placeholder uses debug formatting.
    pub fn is_debug(&self) -> bool {
        self.spec.trim_end().ends_with('?')
    }

    // Returns whether the placeholder formats a pointer. A leading `p` can be a fill
    // character.
    pub fn is_pointer(&self) -> bool {
        self.spec.trim_end().ends_with('p')
    }
}

// A parsed template.
#[derive(Debug, Clone)]
pub struct Template {
    // Literal pieces in order, with `pieces.len() == placeholders.len() + 1`.
    pieces: Vec<String>,
    pub placeholders: Vec<Placeholder>,
}

impl Template {
    // Parses literal text, escaped braces, and field placeholders with optional format specs.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut pieces = vec![String::new()];
        let mut placeholders = Vec::new();
        let mut chars = text.chars().peekable();

        while let Some(c) = chars.next() {
            match c {
                '{' if chars.peek() == Some(&'{') => {
                    chars.next();
                    push(&mut pieces, '{');
                },
                '}' if chars.peek() == Some(&'}') => {
                    chars.next();
                    push(&mut pieces, '}');
                },
                '{' => {
                    let mut inner = String::new();
                    loop {
                        match chars.next() {
                            Some('}') => break,
                            Some(c) => inner.push(c),
                            None => return Err(format!("unclosed `{{` in `{text}`")),
                        }
                    }

                    placeholders.push(Placeholder::parse(&inner)?);
                    pieces.push(String::new());
                },
                '}' => {
                    return Err(format!(
                        "unmatched `}}` in `{text}`; write `}}}}` for a brace"
                    ));
                },
                c => push(&mut pieces, c),
            }
        }

        Ok(Self {
            pieces,
            placeholders,
        })
    }

    // Returns the template as a `format!` string, with each placeholder's name
    // produced by `name`.
    pub fn format_string(&self, mut name: impl FnMut(&Placeholder) -> String) -> String {
        let mut out = String::new();
        for (index, piece) in self.pieces.iter().enumerate() {
            out.push_str(&piece.replace('{', "{{").replace('}', "}}"));
            if let Some(placeholder) = self.placeholders.get(index) {
                out.push('{');
                out.push_str(&name(placeholder));
                if !placeholder.spec.is_empty() {
                    out.push(':');
                    out.push_str(&placeholder.spec);
                }

                out.push('}');
            }
        }

        out
    }
}

fn parse_field_name(name: &str) -> Option<String> {
    let has_invalid_char = name.chars().any(|c| {
        if c.is_ascii() {
            !(c.is_ascii_alphanumeric() || c == '_')
        } else {
            c.is_whitespace() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{feff}')
        }
    });

    if has_invalid_char {
        return None;
    }

    if name.is_ascii() {
        return Some(name.to_owned());
    }

    // The compiler normalizes parsed identifiers to NFC.
    syn::parse_str::<syn::Ident>(name)
        .ok()
        .map(|ident| ident.to_string())
}

fn push(pieces: &mut [String], c: char) {
    if let Some(last) = pieces.last_mut() {
        last.push(c);
    }
}

#[cfg(test)]
mod tests;
