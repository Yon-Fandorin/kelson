//! Formats derived error codes in the package's chosen style.

use proc_macro2::Span;

#[derive(Clone, Copy)]
pub struct CodeStyle {
    format: Format,
    dotted: bool,
}

impl Default for CodeStyle {
    fn default() -> Self {
        Self {
            format: Format::Snake,
            dotted: true,
        }
    }
}

impl CodeStyle {
    pub fn parse(name: &str, span: Span) -> syn::Result<Self> {
        let (dotted, format_name) = name
            .strip_prefix("dot.")
            .map_or((false, name), |name| (true, name));
        let format = match format_name {
            "snake_case" => Format::Snake,
            "SCREAMING_SNAKE_CASE" => Format::UpperSnake,
            "kebab-case" => Format::Kebab,
            "SCREAMING-KEBAB-CASE" => Format::UpperKebab,
            "PascalCase" => Format::Pascal,
            "camelCase" => Format::Camel,
            "lowercase" => Format::Lower,
            "UPPERCASE" => Format::Upper,
            _ => {
                return Err(syn::Error::new(
                    span,
                    format!("unknown error code-style `{name}`"),
                ));
            },
        };

        Ok(Self { format, dotted })
    }

    // Returns the variant's code. An explicit prefix keeps its spelling and is always followed
    // by a dot, even for styles without `dot.`.
    pub fn code(self, prefix: &str, variant: &str, explicit_prefix: bool) -> String {
        if explicit_prefix {
            return format!("{prefix}.{}", self.format.apply(variant));
        }

        if self.dotted {
            format!(
                "{}.{}",
                self.format.apply(prefix),
                self.format.apply(variant)
            )
        } else {
            self.format.apply(&format!("{prefix}_{variant}"))
        }
    }
}

#[derive(Clone, Copy)]
enum Format {
    Snake,
    UpperSnake,
    Kebab,
    UpperKebab,
    Pascal,
    Camel,
    Lower,
    Upper,
}

impl Format {
    fn apply(self, words: &str) -> String {
        match self {
            Self::Snake => words.to_owned(),
            Self::UpperSnake => words.to_ascii_uppercase(),
            Self::Kebab => words.replace('_', "-"),
            Self::UpperKebab => words.replace('_', "-").to_ascii_uppercase(),
            Self::Pascal | Self::Camel => {
                let mut result = String::new();
                for (index, word) in words.split('_').enumerate() {
                    let mut chars = word.chars();
                    if let Some(first) = chars.next() {
                        result.push(if matches!(self, Self::Camel) && index == 0 {
                            first
                        } else {
                            first.to_ascii_uppercase()
                        });

                        result.extend(chars);
                    }
                }

                result
            },
            Self::Lower => words.replace('_', ""),
            Self::Upper => words.replace('_', "").to_ascii_uppercase(),
        }
    }
}

#[cfg(test)]
mod tests;
