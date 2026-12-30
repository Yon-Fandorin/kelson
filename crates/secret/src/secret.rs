use std::{error, fmt, str::FromStr};

use secrecy::ExposeSecret;

/// Nonempty string that hides its value in `Debug` output.
///
/// Call [`expose_secret`](Self::expose_secret) only where the application needs plaintext. It does
/// not implement `Display` or `Serialize`. A clone is one more copy of the plaintext in memory.
///
/// ```compile_fail,E0277
/// use kelson_secret::SecretString;
///
/// let token = SecretString::try_from("example").unwrap();
/// let _ = serde_json::to_string(&token);
/// ```
///
/// `kelson-config` enables the `serde` feature of `kelson-secret`. With this feature,
/// `SecretString` deserializes as a newtype from self-describing formats such as
/// TOML, JSON, and YAML. RON writes a newtype in parentheses unless its `unwrap_newtypes` extension
/// is on. The error for a value that is not a string leaves the value out, but a format can still
/// quote its input, as a TOML parse error quotes the line.
///
/// Use `try_from` or [`str::parse`] to keep the text as written. Only the empty string fails.
///
/// ```
/// use kelson_secret::SecretString;
///
/// let token = SecretString::try_from(String::from("example"))?;
/// assert_eq!(token.expose_secret(), "example");
/// # Ok::<(), kelson_secret::EmptySecret>(())
/// ```
#[derive(Clone)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "schemars",
    schemars(inline, description = "A nonempty secret string.")
)]
pub struct SecretString(
    #[cfg_attr(feature = "schemars", schemars(with = "String"))] secrecy::SecretString,
);

/// An empty string cannot be a [`SecretString`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EmptySecret;

impl TryFrom<String> for SecretString {
    type Error = EmptySecret;

    /// Takes ownership of the secret text.
    ///
    /// # Errors
    ///
    /// Returns [`EmptySecret`] if `text` is empty.
    fn try_from(text: String) -> Result<Self, Self::Error> {
        if text.is_empty() {
            return Err(EmptySecret);
        }

        Ok(Self(text.into()))
    }
}

impl TryFrom<&str> for SecretString {
    type Error = EmptySecret;

    /// Copies the secret text.
    ///
    /// # Errors
    ///
    /// Returns [`EmptySecret`] if `text` is empty.
    fn try_from(text: &str) -> Result<Self, Self::Error> {
        Self::try_from(text.to_owned())
    }
}

impl FromStr for SecretString {
    type Err = EmptySecret;

    /// Copies the secret text.
    ///
    /// # Errors
    ///
    /// Returns [`EmptySecret`] if `text` is empty.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::try_from(text)
    }
}

impl SecretString {
    /// Borrows the plaintext. Keep the returned string out of logs and error messages.
    #[must_use]
    pub fn expose_secret(&self) -> &str {
        self.0.expose_secret()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for EmptySecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("empty secret")
    }
}

impl error::Error for EmptySecret {}
