//! Server-sent events, as they arrive.

use std::{fmt, mem, str, time::Duration, vec};

use reqwest::Response;

use crate::Error;

/// One event of a `text/event-stream` response.
///
/// Each field comes from this event alone. Keep the last `id` and `retry` yourself
/// if you plan to reconnect. A browser drops events without `data`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct SseEvent {
    /// Name of the event. A browser calls one without a name, or with an empty one, `message`.
    pub event: Option<String>,
    /// Lines of data joined by a line feed. An empty `data` field gives an empty string.
    pub data: Option<String>,
    /// Position to send in `Last-Event-ID` when reconnecting. An empty ID clears the position.
    pub id: Option<String>,
    /// How long the server wants a client to wait before it connects again.
    pub retry: Option<Duration>,
}

/// Reason why a stream of events cannot be read any further.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum SseError {
    /// An event is larger than the limit.
    #[error("an event is larger than the limit")]
    TooLarge,
    /// A line is not valid UTF-8.
    #[error("an event is not valid UTF-8")]
    InvalidUtf8,
}

/// Splits bytes into server-sent events, without a connection.
///
/// Reads the [event stream format](https://html.spec.whatwg.org/multipage/server-sent-events.html).
/// It returns events even without data and stops at invalid UTF-8. Blank lines end events.
/// Blocks containing only comments or unknown fields produce no event.
pub struct SseDecoder {
    max_event_bytes: usize,
    // Current line, up to where the bytes end.
    line: Vec<u8>,
    // Length of the finished lines of the current event, without comments.
    size: usize,
    event: SseEvent,
    is_first_line: bool,
    // A line feed right after a carriage return belongs to the same line end.
    is_after_cr: bool,
    has_failed: bool,
}

impl SseDecoder {
    /// Limits each event to `max_event_bytes` bytes across its lines.
    ///
    /// The count excludes line endings and completed comments. An unfinished line
    /// counts even if it starts with a colon.
    #[must_use]
    pub fn new(max_event_bytes: usize) -> Self {
        Self {
            max_event_bytes,
            line: Vec::new(),
            size: 0,
            event: SseEvent::default(),
            is_first_line: true,
            is_after_cr: false,
            has_failed: false,
        }
    }

    /// Returns the events that `bytes` complete, in order.
    ///
    /// The bytes may end anywhere. An error is the last item, and nothing follows it in later
    /// calls. What comes after the last blank line of a stream is not an event.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Result<SseEvent, SseError>> {
        let mut events = Vec::new();
        let mut rest = bytes;
        while !rest.is_empty() && !self.has_failed {
            if mem::take(&mut self.is_after_cr) && rest[0] == b'\n' {
                rest = &rest[1..];
                continue;
            }

            let end = rest.iter().position(|byte| matches!(byte, b'\n' | b'\r'));
            let (part, after) = rest.split_at(end.unwrap_or(rest.len()));
            let result = if self.size + self.line.len() + part.len() > self.max_event_bytes {
                Err(SseError::TooLarge)
            } else {
                self.line.extend_from_slice(part);
                let Some(end) = after.first() else {
                    break;
                };
                self.is_after_cr = *end == b'\r';
                rest = &after[1..];

                self.finish_line()
            };

            self.has_failed = result.is_err();
            events.extend(result.transpose());
        }

        events
    }

    fn finish_line(&mut self) -> Result<Option<SseEvent>, SseError> {
        let line = mem::take(&mut self.line);
        let mut text = str::from_utf8(&line).map_err(|_| SseError::InvalidUtf8)?;
        if mem::take(&mut self.is_first_line) {
            text = text.strip_prefix('\u{feff}').unwrap_or(text);
        }

        if text.is_empty() {
            self.size = 0;
            let event = mem::take(&mut self.event);

            return Ok((event != SseEvent::default()).then_some(event));
        }

        if text.starts_with(':') {
            return Ok(None);
        }

        self.size += line.len();
        let (field, value) = text.split_once(':').unwrap_or((text, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.event.event = Some(value.to_owned()),
            "data" => match &mut self.event.data {
                Some(data) => {
                    data.push('\n');
                    data.push_str(value);
                },
                data => *data = Some(value.to_owned()),
            },
            "id" if !value.contains('\0') => self.event.id = Some(value.to_owned()),
            "retry" if value.bytes().all(|byte| byte.is_ascii_digit()) => {
                // Ignore empty values and numbers too large to fit in a u64.
                if let Ok(milliseconds) = value.parse() {
                    self.event.retry = Some(Duration::from_millis(milliseconds));
                }
            },
            _ => {},
        }

        Ok(None)
    }
}

impl fmt::Debug for SseDecoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SseDecoder").finish_non_exhaustive()
    }
}

/// Reads the events of a response.
///
/// Check the response status before reading. The stream never reconnects on its own.
/// By default, each read can wait up to 30 seconds for the next chunk. Time spent
/// processing an event between calls to [`recv`](Self::recv) does not count.
/// For a slower feed, increase `read_timeout` in
/// [`configure`](crate::HttpClientBuilder::configure).
pub struct SseStream {
    response: Option<Response>,
    decoder: SseDecoder,
    ready: vec::IntoIter<Result<SseEvent, SseError>>,
}

impl SseStream {
    /// Reads events from `response` with the byte limit of [`SseDecoder::new`].
    #[must_use]
    pub fn new(response: Response, max_event_bytes: usize) -> Self {
        Self {
            response: Some(response),
            decoder: SseDecoder::new(max_event_bytes),
            ready: Vec::new().into_iter(),
        }
    }

    /// Returns the next event, or `None` at the end of the stream.
    ///
    /// Dropping the future loses no event, so it can be used in `tokio::select!`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Sse`] for an event that is too large or not UTF-8, and [`Error::Request`]
    /// if the connection breaks. Completed events come first, then the error once.
    /// Later calls return `Ok(None)`.
    pub async fn recv(&mut self) -> Result<Option<SseEvent>, Error> {
        loop {
            if let Some(event) = self.ready.next() {
                return event.map(Some).map_err(Error::Sse);
            }

            let Some(response) = &mut self.response else {
                return Ok(None);
            };

            match response.chunk().await {
                Ok(Some(bytes)) => {
                    self.ready = self.decoder.push(&bytes).into_iter();
                    if self.decoder.has_failed {
                        self.response = None;
                    }
                },
                Ok(None) => {
                    self.response = None;
                    return Ok(None);
                },
                Err(error) => {
                    self.response = None;
                    return Err(error.into());
                },
            }
        }
    }
}

impl fmt::Debug for SseStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SseStream").finish_non_exhaustive()
    }
}
