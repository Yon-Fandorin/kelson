//! Sends a request and decides whether to send it again.

use std::time::Duration;

use backon::{BackoffBuilder, ExponentialBuilder};
use http::{StatusCode, header::RETRY_AFTER};
use reqwest::{Request, Response};

use super::{Attempt, RequestBuilder, SendHandler, answer};
use crate::{
    Error, Resend, Token, client::Shared, error::SourceError, rate_limit::Limits,
    resend::retry_after_at,
};

const MAX_EXPIRATIONS: usize = 3;
const FIRST_WAIT: Duration = Duration::from_millis(500);

pub async fn send(
    builder: RequestBuilder,
    mut handler: Option<&mut (impl SendHandler + ?Sized)>,
) -> Result<Response, Error> {
    let client = &builder.client.shared;
    let mut request = builder.request.build()?;
    let limits = Limits::new(&client.rate_limits, builder.rate_limits);
    check_origin(client, &request)?;

    for (name, value) in &client.headers {
        if !request.headers().contains_key(name) {
            request.headers_mut().insert(name, value.clone());
        }
    }

    let resend = builder
        .resend
        .or(client.resend)
        .unwrap_or_else(|| Resend::for_method(request.method()));
    let mut waits = ExponentialBuilder::new()
        .with_min_delay(FIRST_WAIT)
        .without_max_delay()
        .with_max_times(client.max_retries)
        .with_jitter()
        .build();
    let login = client.credential.login();
    let mut retried_after_401 = false;
    let mut previous = None;
    let mut number = 1;
    let mut waited = Duration::ZERO;

    loop {
        let token = match prepare(client, &mut request, login, &limits).await {
            Ok(token) => token,
            Err(Error::SignInChanged) => {
                // A retry belongs to the previous sign-in, so keep its last result.
                return previous.unwrap_or(Err(Error::SignInChanged));
            },
            Err(error) => return Err(error),
        };

        // Save the request before adding this attempt's signature or query parameters.
        let copy = match resend {
            Resend::Never => None,
            _ => request.try_clone(),
        };
        for change in &client.before_send {
            change(&mut request).map_err(Error::BeforeSend)?;
            check_origin(client, &request)?;
        }
        if let Some(handler) = &mut handler {
            handler
                .before_send(number, &mut request)
                .map_err(Error::BeforeSend)?;
            check_origin(client, &request)?;
        }

        // A callback can replace a buffered body with a stream.
        let copy = copy.filter(|_| request.body().is_none_or(|body| body.as_bytes().is_some()));
        // reqwest omits the fragment from the response URL.
        let mut url = request.url().clone();
        url.set_fragment(None);
        let (response, redirected) = client.execute(request).await;
        let answer = match response {
            Ok(response) => {
                if let Some(handler) = &mut handler {
                    handler.on_response(number, &response);
                }
                answer::read(client, response, handler.is_some()).await
            },
            Err(error) => Err(error),
        };
        let (result, body) = match answer {
            Ok((response, bytes)) => (Ok(response), bytes),
            Err(error) => (Err(Error::from(error)), None),
        };
        if let Ok(response) = &result
            && !answer::is_error(response.status())
        {
            return result;
        }

        // A second 401 can mean that the user lacks permission. Keep the new token.
        let refused = if !retried_after_401
            && let (Some(token), Ok(response)) = (token, &result)
            && response.status() == StatusCode::UNAUTHORIZED
            && response.url().origin() == url.origin()
        {
            token.reject();
            retried_after_401 = true;
            true
        } else {
            false
        };

        // A server that redirects has already received the request and may have acted on it.
        let copy = copy.filter(|_| {
            (!redirected || resend == Resend::EvenIfProcessed)
                && result
                    .as_ref()
                    .ok()
                    .is_none_or(|response| *response.url() == url)
        });
        let backoff = if copy.is_none() {
            None
        } else if refused {
            Some(Duration::ZERO)
        } else if is_retryable(&result, resend) {
            waits.next()
        } else {
            None
        };
        let mut wait = backoff
            .and_then(|delay| retry_delay(delay, &result, client))
            .filter(|delay| {
                waited
                    .checked_add(*delay)
                    .is_some_and(|sum| sum <= client.max_retry_wait)
            });
        if let Some(handler) = &mut handler {
            wait = handler.retry(&Attempt {
                number,
                result: &result,
                body: body.as_deref(),
                wait,
                waited,
            });
        }
        let (Some(copy), Some(wait)) = (copy, wait) else {
            return result;
        };

        tracing::debug!(
            status = result.as_ref().ok().map(|r| r.status().as_u16()),
            wait_ms = wait.as_millis(),
            "sending the request again"
        );
        client.clock.sleep(wait).await;
        waited = waited.saturating_add(wait);
        number += 1;
        previous = Some(result);
        request = copy;
    }
}

fn check_origin(client: &Shared, request: &Request) -> Result<(), Error> {
    let origin = request.url().origin();
    if origin != client.origin.origin() {
        return Err(Error::Setup(format!(
            "{} is not the address of this client; create another client for it",
            origin.ascii_serialization()
        )));
    }

    Ok(())
}

// Waits for the limits, puts a token in the request and counts it as started.
async fn prepare(
    client: &Shared,
    request: &mut Request,
    login: u64,
    limits: &Limits,
) -> Result<Option<Token>, Error> {
    let source = client.credential.source();
    let mut token: Option<Token> = None;
    let mut expirations = 0;
    loop {
        while limits.wait_if_full(&*client.clock).await {
            // A live token breaks the run even if another request takes this slot.
            if expirations > 0
                && let (Some(held), Some(source)) = (&token, source)
                && held
                    .expires_at
                    .is_none_or(|at| at > source.clock().wall_time())
            {
                expirations = 0;
            }
        }
        if client.credential.login() != login {
            return Err(Error::SignInChanged);
        }

        // Prefer a replacement issued during the wait. Otherwise keep a live token past
        // its renewal time, since issuing another one can take the last slot again.
        if let (Some(held), Some(source)) = (token.take(), source) {
            token = source.current().await;
            if source.login() != login {
                return Err(Error::SignInChanged);
            }
            if token.is_some() {
                expirations = 0;
            } else if held
                .expires_at
                .is_some_and(|at| at <= source.clock().wall_time())
            {
                expirations += 1;
                if expirations == MAX_EXPIRATIONS {
                    return Err(SourceError::Expired.into());
                }
            } else if !held.is_refused() {
                token = Some(held);
            }
        }
        token = client.credential.apply(request, login, token).await?;
        if limits.try_start(&*client.clock) {
            return Ok(token);
        }
    }
}

fn is_retryable(result: &Result<Response, Error>, resend: Resend) -> bool {
    match result {
        Ok(response) => {
            resend == Resend::EvenIfProcessed
                && matches!(response.status().as_u16(), 429 | 502..=504)
        },
        Err(Error::Request(error)) if error.is_connect() => resend != Resend::Never,
        Err(Error::Request(error)) => {
            resend == Resend::EvenIfProcessed && error.is_request() && !error.is_timeout()
        },
        Err(_) => false,
    }
}

// A missing Retry-After uses the backoff. An invalid delay ends the retry loop.
fn retry_delay(
    backoff: Duration,
    result: &Result<Response, Error>,
    client: &Shared,
) -> Option<Duration> {
    match result {
        Ok(response) if response.headers().contains_key(RETRY_AFTER) => {
            retry_after_at(response.headers(), client.clock.wall_time())
        },
        _ => Some(backoff),
    }
}
