//! One request to a token endpoint and its answer.

use std::{
    error::Error as StdError,
    fmt,
    sync::Arc,
    time::{Duration, SystemTime},
};

use http::{StatusCode, header::ACCEPT};
use serde_json::Value;
use tokio::{sync::OnceCell, time::timeout};

use crate::{
    BoxError, Clock, Error, SecretString, Token,
    client::{ERROR_BODY_TIMEOUT, default_client},
    resend::retry_after_at,
};

// GitHub and Slack use their own codes for the invalid grant in RFC 6749.
const SIGN_IN_CODES: [&str; 3] = [
    "invalid_grant",
    "bad_refresh_token",
    "invalid_refresh_token",
];

#[derive(Clone)]
pub struct Endpoint {
    url: String,
    client_id: String,
    pub secret: Option<SecretString>,
    pub in_body: bool,
    parameters: Vec<(String, String)>,
    // Clones share the client that the first request creates.
    http: Arc<OnceCell<reqwest::Client>>,
}

impl Endpoint {
    pub fn new(url: String, client_id: String) -> Self {
        Self {
            url,
            client_id,
            secret: None,
            in_body: false,
            parameters: Vec::new(),
            http: Arc::default(),
        }
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    pub fn parameters(&self) -> impl Iterator<Item = (&str, &str)> {
        self.parameters
            .iter()
            .map(|(name, value)| (&**name, &**value))
    }

    pub fn add_parameter(&mut self, name: String, value: String) {
        self.parameters.push((name, value));
    }

    pub fn set_http(&mut self, client: reqwest::Client) {
        self.http = Arc::new(OnceCell::new_with(Some(client)));
    }

    pub async fn request(
        &self,
        grant: &str,
        fields: &[(&str, &str)],
        clock: &dyn Clock,
    ) -> Result<Token, BoxError> {
        let http = self
            .http
            .get_or_try_init(|| async { default_client(&self.url) })
            .await?;

        let mut form = vec![("grant_type", grant)];
        form.extend_from_slice(fields);
        form.extend(self.parameters());

        let mut request = http.post(&self.url).header(ACCEPT, "application/json");
        match &self.secret {
            Some(secret) if !self.in_body => {
                // RFC 6749 section 2.3.1 encodes both values before they are joined.
                let secret = encoded(secret.expose_secret());
                request = request.basic_auth(encoded(&self.client_id), Some(secret));
            },
            secret => {
                form.push(("client_id", &self.client_id));
                form.extend(secret.iter().map(|s| ("client_secret", s.expose_secret())));
            },
        }

        // Count the time spent waiting for the response against the token's lifetime.
        let asked_at = clock.wall_time();
        let response = request.form(&form).send().await?;
        let status = response.status();
        let retry_after = retry_after_at(response.headers(), clock.wall_time());
        let body = if status.is_success() {
            response.bytes().await?
        } else {
            // Preserve the refusal and Retry-After even when its description never arrives.
            timeout(ERROR_BODY_TIMEOUT, response.bytes())
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default()
        };
        let answer: Value = serde_json::from_slice(&body).unwrap_or_default();

        // Some servers return an error even with HTTP 200 and an access token.
        if status.is_success()
            && answer["error"].is_null()
            && let Some(token) = token(&answer, asked_at)
        {
            return Ok(token);
        }

        Err(refused(&answer, grant, status, retry_after))
    }
}

fn encoded(text: &str) -> String {
    form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

fn token(answer: &Value, asked_at: SystemTime) -> Option<Token> {
    let secret = |name| SecretString::try_from(answer[name].as_str()?).ok();
    // Some servers send the number as text.
    let expires_in = &answer["expires_in"];
    let seconds = expires_in
        .as_u64()
        .or_else(|| expires_in.as_str()?.parse().ok());

    let mut token = Token::new(secret("access_token")?);
    token.refresh_token = secret("refresh_token");
    token.expires_at =
        seconds.and_then(|seconds| asked_at.checked_add(Duration::from_secs(seconds)));

    Some(token)
}

fn refused(
    answer: &Value,
    grant: &str,
    status: StatusCode,
    retry_after: Option<Duration>,
) -> BoxError {
    let refusal = Refusal {
        status,
        code: answer["error"].as_str().map(str::to_owned),
        description: answer["error_description"].as_str().map(Description::new),
        retry_after,
    };

    let code = refusal.code.as_deref().unwrap_or_default();
    if grant != "client_credentials" && SIGN_IN_CODES.contains(&code) {
        return Error::SignInRequired(Arc::new(refusal)).into();
    }

    refusal.into()
}

/// Answer of a token endpoint without a token.
#[derive(Debug)]
pub struct Refusal {
    pub status: StatusCode,
    code: Option<String>,
    description: Option<Description>,
    pub retry_after: Option<Duration>,
}

impl Refusal {
    pub fn is_transient(&self) -> bool {
        self.status == StatusCode::TOO_MANY_REQUESTS || self.status.is_server_error()
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the token server answered {}", self.status.as_u16())?;
        match &self.code {
            Some(code) => write!(f, " with {code}")?,
            None => f.write_str(" without a token")?,
        }

        if self.code.as_deref() == Some("invalid_client") {
            f.write_str(" (some servers need `credentials_in_body`)")?;
        }

        Ok(())
    }
}

impl StdError for Refusal {
    // The server may name a user. Keep its description out of the displayed error.
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.description
            .as_ref()
            .map(|description| description as _)
    }
}

/// What a server says about its refusal.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Description(String);

impl Description {
    pub fn new(text: &str) -> Self {
        Self(text.to_owned())
    }
}
