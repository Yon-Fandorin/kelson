//! The header that proves who sends a request.

use std::fmt;

use base64::{Engine, engine::general_purpose::STANDARD};
use http::{HeaderName, HeaderValue, header::AUTHORIZATION};
use reqwest::Request;

use crate::{Error, SecretString, Token, TokenSource, error::SourceError};

/// Credential that a client sends with each request.
///
/// `Debug` output hides the value.
#[derive(Clone)]
pub struct Auth {
    header: String,
    value: Value,
}

#[derive(Clone)]
enum Value {
    None,
    Fixed(String),
    Token {
        source: TokenSource,
        prefix: &'static str,
    },
}

impl Auth {
    /// Sends `Authorization: Bearer` with a token that does not change.
    #[must_use]
    pub fn bearer(token: SecretString) -> Self {
        Self::fixed(
            AUTHORIZATION.as_str(),
            format!("Bearer {}", token.expose_secret()),
        )
    }

    /// Sends `Authorization: Basic` with a user name and a password.
    ///
    /// Some APIs take a key as the user name and no password.
    #[must_use]
    pub fn basic(user: &str, password: Option<SecretString>) -> Self {
        let password = password.as_ref().map_or("", SecretString::expose_secret);
        let pair = STANDARD.encode(format!("{user}:{password}"));

        Self::fixed(AUTHORIZATION.as_str(), format!("Basic {pair}"))
    }

    /// Sends a header such as `x-api-key`.
    #[must_use]
    pub fn header(name: impl Into<String>, value: SecretString) -> Self {
        Self::fixed(name, value.expose_secret())
    }

    /// Sends the current token of `tokens` in a header other than `Authorization`, without
    /// `Bearer`.
    #[must_use]
    pub fn token_header(name: impl Into<String>, tokens: TokenSource) -> Self {
        Self {
            header: name.into(),
            value: Value::Token {
                source: tokens,
                prefix: "",
            },
        }
    }

    /// Sends no credential, for a public API or for the request that issues a token.
    #[must_use]
    pub fn none() -> Self {
        Self {
            header: AUTHORIZATION.to_string(),
            value: Value::None,
        }
    }

    fn fixed(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            header: name.into(),
            value: Value::Fixed(value.into()),
        }
    }
}

impl From<TokenSource> for Auth {
    /// Sends `Authorization: Bearer` with the current token.
    fn from(source: TokenSource) -> Self {
        Self {
            header: AUTHORIZATION.to_string(),
            value: Value::Token {
                source,
                prefix: "Bearer ",
            },
        }
    }
}

impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Auth").finish_non_exhaustive()
    }
}

/// Credential whose fixed parts are known to fit in a header.
pub struct Credential {
    header: HeaderName,
    value: Checked,
}

enum Checked {
    None,
    Fixed(HeaderValue),
    Token {
        source: TokenSource,
        prefix: &'static str,
    },
}

impl Credential {
    pub fn new(auth: Auth) -> Result<Self, Error> {
        let value = match auth.value {
            Value::None => Checked::None,
            Value::Fixed(value) => {
                let value = secret_value(&value).ok_or_else(|| {
                    Error::Setup("a secret has a character that a header cannot carry".into())
                })?;

                Checked::Fixed(value)
            },
            Value::Token { source, prefix } => Checked::Token { source, prefix },
        };

        Ok(Self {
            header: header_name(&auth.header)?,
            value,
        })
    }

    pub fn source(&self) -> Option<&TokenSource> {
        match &self.value {
            Checked::Token { source, .. } => Some(source),
            _ => None,
        }
    }

    // Returns the number of the current sign-in.
    pub fn login(&self) -> u64 {
        self.source().map_or(0, TokenSource::login)
    }

    // Puts the credential of the sign-in in the request and returns the token, if it has one.
    pub async fn apply(
        &self,
        request: &mut Request,
        login: u64,
        current: Option<Token>,
    ) -> Result<Option<Token>, Error> {
        let (value, token) = match &self.value {
            Checked::None => return Ok(None),
            Checked::Fixed(value) => (value.clone(), None),
            Checked::Token { source, prefix } => {
                let token = match current {
                    Some(token) => token,
                    None => source.token_of(login).await?,
                };
                let value = format!("{prefix}{}", token.access_token.expose_secret());

                (
                    secret_value(&value).ok_or(SourceError::Unsendable)?,
                    Some(token),
                )
            },
        };
        request.headers_mut().insert(self.header.clone(), value);

        Ok(token)
    }
}

pub fn header_name(name: &str) -> Result<HeaderName, Error> {
    // The name is left out of the error, since the name and the value may have been swapped.
    name.parse()
        .map_err(|_| Error::Setup("invalid header name".into()))
}

pub fn secret_value(value: &str) -> Option<HeaderValue> {
    let mut value = HeaderValue::from_bytes(value.as_bytes()).ok()?;
    value.set_sensitive(true);

    Some(value)
}
