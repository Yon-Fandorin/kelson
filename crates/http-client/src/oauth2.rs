//! Tokens from an OAuth 2.0 token endpoint.

pub mod endpoint;
pub mod sign_in;

use std::{fmt, sync::Arc, time::UNIX_EPOCH};

use kelson_time::SystemClock;

use self::endpoint::Endpoint;
use crate::{
    BoxError, Clock, Error, SecretString, SignIn, Token, TokenSourceBuilder, TokenStore,
    error::Failure,
};

/// Client for an OAuth 2.0 token endpoint.
///
/// Use [`client_credentials`](Self::client_credentials) for the application itself or
/// [`signed_in`](Self::signed_in) for a user who signs in through a browser. If the
/// application already has a refresh token, start with [`refresh_token`](Self::refresh_token).
/// Token requests use a form and ask for a JSON response.
#[derive(Clone)]
pub struct OAuth2 {
    endpoint: Endpoint,
    redirect_uri: Option<String>,
    clock: Arc<dyn Clock>,
}

impl OAuth2 {
    /// Starts with the address that issues tokens and the ID of the application.
    #[must_use]
    pub fn new(token_url: impl Into<String>, client_id: impl Into<String>) -> Self {
        Self {
            endpoint: Endpoint::new(token_url.into(), client_id.into()),
            redirect_uri: None,
            clock: Arc::new(SystemClock),
        }
    }

    /// Sets the client secret. Leave it out for a public client that uses PKCE.
    #[must_use]
    pub fn client_secret(mut self, secret: SecretString) -> Self {
        self.endpoint.secret = Some(secret);
        self
    }

    /// Sends the client ID and secret in the form instead of using HTTP Basic authentication.
    ///
    /// Try it if the server answers `invalid_client`.
    #[must_use]
    pub fn credentials_in_body(mut self) -> Self {
        self.endpoint.in_body = true;
        self
    }

    /// Adds a parameter such as `scope` or `audience` to every token request and to the address of
    /// [`sign_in`](Self::sign_in).
    #[must_use]
    pub fn parameter(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.endpoint.add_parameter(name.into(), value.into());
        self
    }

    /// Sets the address to which the server sends the user back after the sign-in.
    #[must_use]
    pub fn redirect_uri(mut self, uri: impl Into<String>) -> Self {
        self.redirect_uri = Some(uri.into());
        self
    }

    /// Sends token requests with a client that you configured, for example with a proxy.
    ///
    /// Turn its redirects off, since a redirect can send the client secret to another host. The
    /// default client does not follow any.
    #[must_use]
    pub fn reqwest(mut self, client: reqwest::Client) -> Self {
        self.endpoint.set_http(client);
        self
    }

    /// Reads the time from `clock`, for tests. The sources that you create later use it too.
    #[must_use]
    pub fn clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// Gets tokens for the application itself.
    pub fn client_credentials(&self) -> TokenSourceBuilder {
        let endpoint = self.endpoint.clone();
        TokenSourceBuilder::new(None, Arc::clone(&self.clock), move |_, clock| {
            let endpoint = endpoint.clone();
            async move { endpoint.request("client_credentials", &[], &*clock).await }
        })
    }

    /// Uses and renews the token of a signed-in user in `store`.
    ///
    /// Requests fail with [`Error::SignInRequired`] while the store has no token or the server
    /// refuses the one it has. After a sign-in, pass the token from
    /// [`finish_sign_in`](Self::finish_sign_in) to
    /// [`TokenSource::replace`](crate::TokenSource::replace).
    pub fn signed_in(&self, store: impl TokenStore) -> TokenSourceBuilder {
        self.renewing(None).store(store)
    }

    /// Uses a refresh token from the settings.
    ///
    /// If the server replaces the refresh token each time, the one in the settings works once. Then
    /// add a [`store`](TokenSourceBuilder::store) to keep the next one. A token in the store is
    /// used in place of the settings, so empty the store when you change the settings.
    pub fn refresh_token(&self, token: SecretString) -> TokenSourceBuilder {
        // An expired token leads to a renewal, so the value in place of an access token is not
        // sent.
        let mut initial = Token::new(token.clone());
        initial.refresh_token = Some(token);
        initial.expires_at = Some(UNIX_EPOCH);

        self.renewing(Some(initial))
    }

    /// Starts a sign-in with an authorization code, PKCE and a random state.
    ///
    /// `authorize_url` is the address of the sign-in page and may have parameters of its own, such
    /// as `access_type=offline`. The random values come from the operating system.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Setup`] if `authorize_url` is not a URL or if the operating system has no
    /// random numbers.
    pub fn sign_in(&self, authorize_url: &str) -> Result<SignIn, Error> {
        let mut parameters = vec![("client_id", self.endpoint.client_id())];
        parameters.extend(self.redirect_parameter());
        parameters.extend(self.endpoint.parameters());

        sign_in::start(authorize_url, &parameters)
    }

    /// Checks the callback of a sign-in and exchanges its code for a token.
    ///
    /// Take [`SignIn::secret`] from the user's session. Pass the raw query string with or
    /// without the leading `?`. The state must match before the client sends the code.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Setup`] if `query` is the whole URL or starts with its path. Returns
    /// [`Error::SignInRequired`] if the state does not match, the user declined, the code
    /// is missing or empty, or the server refuses the code. Returns [`Error::Token`] for
    /// other failures.
    pub async fn finish_sign_in(&self, secret: &SecretString, query: &str) -> Result<Token, Error> {
        let (code, verifier) = sign_in::read_callback(secret, query)?;

        self.exchange(&code, Some(verifier)).await
    }

    /// Exchanges an authorization code for a token, if something else made the sign-in address.
    ///
    /// Compare the state of the callback first. Pass the PKCE verifier if the address had a
    /// challenge.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] if the server refuses the code, for example because it is
    /// too old, and [`Error::Token`] for other failures.
    pub async fn exchange(&self, code: &str, pkce_verifier: Option<&str>) -> Result<Token, Error> {
        let mut form = vec![("code", code)];
        form.extend(self.redirect_parameter());
        form.extend(pkce_verifier.map(|verifier| ("code_verifier", verifier)));

        self.endpoint
            .request("authorization_code", &form, &*self.clock)
            .await
            .map_err(|error| Failure::from(error).into())
    }

    fn redirect_parameter(&self) -> Option<(&str, &str)> {
        Some(("redirect_uri", self.redirect_uri.as_deref()?))
    }

    fn renewing(&self, initial: Option<Token>) -> TokenSourceBuilder {
        let endpoint = self.endpoint.clone();
        TokenSourceBuilder::new(initial, Arc::clone(&self.clock), move |previous, clock| {
            let endpoint = endpoint.clone();
            async move {
                let Some(previous) = previous else {
                    return Err(needs_sign_in("no token is saved"));
                };
                let Some(refresh_token) = previous.refresh_token else {
                    return Err(needs_sign_in("the saved token cannot be renewed"));
                };

                let form = [("refresh_token", refresh_token.expose_secret())];
                let mut token = endpoint.request("refresh_token", &form, &*clock).await?;
                token.refresh_token.get_or_insert(refresh_token);

                Ok(token)
            }
        })
    }
}

fn needs_sign_in(reason: &str) -> BoxError {
    Error::SignInRequired(BoxError::from(reason).into()).into()
}

impl fmt::Debug for OAuth2 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuth2").finish_non_exhaustive()
    }
}
