//! Builds the sign-in URL and checks the callback.

use std::{fmt, sync::Arc};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::Url;
use sha2::{Digest, Sha256};

use super::endpoint::Description;
use crate::{BoxError, Error, SecretString};

/// A sign-in awaiting a callback.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SignIn {
    /// URL to open in the user's browser.
    pub url: String,
    /// State and PKCE verifier to keep in the user's session until the callback.
    ///
    /// Use this value once. Taking it from the callback would let someone else choose
    /// which account the user signs in to.
    pub secret: SecretString,
}

/// Builds the sign-in URL and the secret for its callback.
pub fn start(authorize_url: &str, parameters: &[(&str, &str)]) -> Result<SignIn, Error> {
    let mut url = Url::parse(authorize_url)
        .map_err(|error| Error::Setup(format!("invalid address of the sign-in: {error}")))?;
    let (state, verifier) = (random()?, random()?);
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .extend_pairs(parameters)
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge(&verifier))
        .append_pair("code_challenge_method", "S256");

    // Neither value has a dot.
    let secret = SecretString::try_from(format!("{state}.{verifier}"))
        .map_err(|error| Error::Setup(error.to_string()))?;

    Ok(SignIn {
        url: url.into(),
        secret,
    })
}

/// Returns the code of the callback and the PKCE verifier of the sign-in that it belongs to.
pub fn read_callback<'a>(
    secret: &'a SecretString,
    query: &str,
) -> Result<(String, &'a str), Error> {
    let query = query.strip_prefix('?').unwrap_or(query);
    // A URL in a parameter value, such as `iss=https://example.com`, is fine.
    if query.starts_with('/') || Url::parse(query).is_ok() {
        let reason = "pass only the part of the callback URL after `?`, not the whole URL";
        return Err(Error::Setup(reason.into()));
    }

    let value = |name| {
        let mut pairs = form_urlencoded::parse(query.as_bytes());

        pairs.find(|(key, _)| key == name).map(|(_, value)| value)
    };

    let expected = secret.expose_secret().split_once('.');
    let Some((_, verifier)) =
        expected.filter(|(state, _)| value("state").as_deref() == Some(state))
    else {
        return Err(refused("the callback belongs to another sign-in"));
    };

    // A refusal takes precedence even if the callback also carries a code.
    let error = value("error");
    let description = value("error_description");
    if error.is_some() || description.is_some() {
        let declined = Declined {
            code: error.map(|code| code.into_owned()),
            description: description.as_deref().map(Description::new),
        };
        return Err(Error::SignInRequired(Arc::new(declined)));
    }

    let code = value("code")
        .filter(|code| !code.is_empty())
        .ok_or_else(|| refused("the callback has no code"))?;

    Ok((code.into_owned(), verifier))
}

#[derive(Debug, thiserror::Error)]
struct Declined {
    code: Option<String>,
    #[source]
    description: Option<Description>,
}

impl fmt::Display for Declined {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the sign-in failed")?;
        if let Some(code) = &self.code {
            write!(f, " with {code}")?;
        }

        Ok(())
    }
}

fn refused(reason: &str) -> Error {
    Error::SignInRequired(BoxError::from(reason).into())
}

fn random() -> Result<String, Error> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| Error::Setup(format!("no random numbers: {error}")))?;

    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))
}

#[cfg(test)]
mod tests;
