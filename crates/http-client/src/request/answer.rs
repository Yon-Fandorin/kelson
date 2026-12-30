//! Reads a response for status detection or a retry decision.

use std::{
    collections::VecDeque,
    mem,
    pin::Pin,
    task::{Context, Poll},
};

use http::{HeaderMap, StatusCode, header::CONTENT_TYPE, response::Parts};
use http_body::{Body as HttpBody, Frame, SizeHint};
use http_body_util::{BodyExt, Limited};
use reqwest::{Body, Response, ResponseBuilderExt, Url};
use tokio::time::timeout;

use crate::client::{ERROR_BODY_TIMEOUT, Shared};

const PREVIEW_LIMIT: usize = 64 * 1024;

type Bytes = <Body as HttpBody>::Data;

pub fn is_error(status: StatusCode) -> bool {
    status.is_client_error() || status.is_server_error()
}

/// Returns the response and any complete error body available to the application.
pub async fn read(
    client: &Shared,
    response: Response,
    preview: bool,
) -> reqwest::Result<(Response, Option<Bytes>)> {
    let error_status = is_error(response.status());
    let inspect = preview && error_status;
    let configured = client.max_response_bytes.is_some() || client.status_from_body.is_some();
    let apply = configured && !is_event_stream(response.headers());
    if !apply && !inspect {
        return Ok((response, None));
    }

    let url = response.url().clone();
    let (mut parts, mut body) = http::Response::<Body>::from(response).into_parts();
    if apply && let Some(max_bytes) = client.max_response_bytes {
        body = Body::wrap(Limited::new(body, max_bytes));
    }

    let judge = client.status_from_body.as_ref().filter(|_| apply);
    let mut bytes = None;
    if judge.is_some() && !error_status && !preview {
        // Keep the ordinary send path for status detection without a retry callback.
        let data = body
            .collect()
            .await
            .map_err(|error| error.with_url(url.clone()))?
            .to_bytes();
        body = data.clone().into();
        bytes = Some(data);
    } else if inspect || judge.is_some() {
        // Status detection needs the whole body even when the preview would be too large.
        let limit = if judge.is_some() {
            usize::MAX
        } else {
            PREVIEW_LIMIT
        };
        (body, bytes) = peek(body, limit, error_status)
            .await
            .map_err(|error| error.with_url(url.clone()))?;
    }
    if let Some(judge) = judge {
        parts.status = judge(
            parts.status,
            &parts.headers,
            bytes.as_deref().unwrap_or_default(),
        );
    }

    let preview = bytes.filter(|data| preview && data.len() <= PREVIEW_LIMIT);
    Ok((rebuild(parts, body, url), preview))
}

// Keep the frames outside the timed future so cancellation leaves the response intact.
async fn peek(
    mut body: Body,
    limit: usize,
    error_status: bool,
) -> reqwest::Result<(Body, Option<Bytes>)> {
    let hint = body.size_hint();
    let mut frames = VecDeque::new();
    let read = async {
        let mut bytes = Vec::new();
        while let Some(frame) = body.frame().await {
            let frame = frame?;
            if let Some(data) = frame.data_ref() {
                if data.len() > limit - bytes.len() {
                    frames.push_back(Ok(frame));
                    return Ok(None);
                }
                bytes.extend_from_slice(data);
            }
            frames.push_back(Ok(frame));
        }
        Ok(Some(Bytes::from(bytes)))
    };

    let bytes = if error_status {
        match timeout(ERROR_BODY_TIMEOUT, read).await {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(error)) => {
                frames.push_back(Err(error));
                None
            },
            Err(_) => None,
        }
    } else {
        // Only status detection reads successful responses. Its original deadlines still apply.
        read.await?
    };
    let rest = bytes.is_none().then_some(body);
    Ok((Body::wrap(Replay { frames, rest, hint }), bytes))
}

// The original body retains reqwest's read and request deadlines.
struct Replay {
    frames: VecDeque<reqwest::Result<Frame<Bytes>>>,
    rest: Option<Body>,
    hint: SizeHint,
}

impl HttpBody for Replay {
    type Data = Bytes;
    type Error = reqwest::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<reqwest::Result<Frame<Bytes>>>> {
        if let Some(frame) = self.frames.pop_front() {
            if let Ok(frame) = &frame
                && let Some(data) = frame.data_ref()
            {
                let length = data.len() as u64;
                let lower = self.hint.lower().saturating_sub(length);
                self.hint.set_lower(lower);
                if let Some(upper) = self.hint.upper() {
                    self.hint.set_upper(upper.saturating_sub(length));
                }
            }
            return Poll::Ready(Some(frame));
        }
        match &mut self.rest {
            Some(body) => Pin::new(body).poll_frame(cx),
            None => Poll::Ready(None),
        }
    }

    fn size_hint(&self) -> SizeHint {
        if self.frames.is_empty()
            && let Some(body) = &self.rest
        {
            return body.size_hint();
        }
        self.hint
    }
}

fn is_event_stream(headers: &HeaderMap) -> bool {
    let Some(value) = headers.get(CONTENT_TYPE) else {
        return false;
    };
    let media_type = value
        .as_bytes()
        .split(|&byte| byte == b';')
        .next()
        .unwrap_or_default();
    media_type
        .trim_ascii()
        .eq_ignore_ascii_case(b"text/event-stream")
}

// reqwest keeps the URL of a response outside its parts, so it has to be put back.
fn rebuild(mut parts: Parts, body: Body, url: Url) -> Response {
    let mut with_url = http::Response::builder().url(url);
    if let Some(extensions) = with_url.extensions_mut() {
        parts.extensions.extend(mem::take(extensions));
    }

    http::Response::from_parts(parts, body).into()
}
