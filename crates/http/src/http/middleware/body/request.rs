use std::{
    mem,
    pin::Pin,
    task::{Context, Poll, ready},
    time::Duration,
};

use axum::{
    Error,
    body::{Body, Bytes, HttpBody},
    extract::Request,
    http::{HeaderMap, Version, header},
};
use http_body::{Frame, SizeHint};
use tokio::{
    runtime,
    sync::oneshot,
    time::{self, Sleep},
};

use super::unread::Unread;

// Chunks of at least this length pass through without a copy, and joined chunks are passed
// on once they reach it. hyper allocates at least 8 KiB for a read and a chunk keeps the
// whole allocation, so this is half of it.
const ENOUGH_BYTES: usize = 4 * 1024;

// Times that a short chunk is passed on as soon as nothing more has arrived. After these,
// the body waits `GATHER_TIME` for more, because a reader keeps each chunk that it gets and
// chunks that keep arriving one at a time take many times their length that way.
const PROMPT_CHUNKS: usize = 1024;

// How long the body waits for more chunks to join. A timer can take longer: up to two
// milliseconds on Linux, and about 15 on Windows.
const GATHER_TIME: Duration = Duration::from_millis(1);

type Item = Option<Result<Frame<Bytes>, Error>>;

// Request body that joins small chunks and gives back what the application leaves unread.
//
// A reader such as `Bytes` or `Json` keeps every chunk until the body ends, and each chunk
// keeps its read buffer. Without joining, a body of small chunks takes from tens to
// thousands of times its length in memory. Chunks that arrive slowly are barely joined,
// because few of them arrive during one wait.
pub struct RequestBody {
    inner: Body,

    // Whether the client still waits for 100 Continue before it sends the body.
    client_waits: bool,

    // Whether `inner` has failed, after which the connection cannot take another request.
    failed: bool,

    // Small chunks that have not been passed on.
    joined: Vec<u8>,

    // What `inner` returned after the chunks in `joined`.
    next: Option<Item>,

    // Whether the last poll gave `inner` another turn to return a chunk.
    yielded: bool,

    // Joined chunks passed on while still short, counted up to `PROMPT_CHUNKS`.
    prompt_passes: usize,

    // Runtime of the request, whose timer the body waits with.
    runtime: Option<runtime::Id>,

    // Timer for gathering more chunks once `prompt_passes` reaches its limit.
    gathering: Option<Pin<Box<Sleep>>>,

    // Channel that receives the unread body or `None` if the service cannot read it.
    unread: Option<oneshot::Sender<Option<Body>>>,
}

impl RequestBody {
    // Wraps the body of `request` in a `RequestBody` unless it has already ended. Returns a
    // receiver for what is left unread, except over HTTP/2, where leaving a body unread does
    // not close the connection.
    pub fn wrap(request: &mut Request) -> Option<Unread> {
        if request.body().is_end_stream() {
            return None;
        }

        let (unread, rest) = oneshot::channel();
        let body = Self {
            inner: mem::take(request.body_mut()),
            client_waits: waits_for_continue(request.version(), request.headers()),
            failed: false,
            joined: Vec::new(),
            next: None,
            yielded: false,
            prompt_passes: 0,
            runtime: runtime::Handle::try_current()
                .ok()
                .map(|runtime| runtime.id()),
            gathering: None,
            unread: Some(unread),
        };

        *request.body_mut() = Body::new(body);

        (request.version() < Version::HTTP_2).then_some(Unread(rest))
    }

    // Passes the joined chunks on, or waits for more, now that `inner` has none ready.
    fn pass_or_wait(&mut self, cx: &mut Context<'_>) -> Poll<Item> {
        if self.prompt_passes < PROMPT_CHUNKS {
            // An HTTP/1 connection hands over one chunk each time it runs. Let it run once
            // more before concluding that no other chunk has arrived.
            if !self.yielded {
                self.yielded = true;
                cx.waker().wake_by_ref();

                return Poll::Pending;
            }

            self.prompt_passes += 1;
        } else if runtime::Handle::try_current().is_ok_and(|now| self.runtime == Some(now.id())) {
            // Only the runtime of the request is known to have a timer. A thread that reads
            // the body may be outside Tokio, or run a runtime without one.
            let gathering = self
                .gathering
                .get_or_insert_with(|| Box::pin(time::sleep(GATHER_TIME)));
            ready!(gathering.as_mut().poll(cx));
        }

        self.pass_joined()
    }

    fn pass_joined(&mut self) -> Poll<Item> {
        self.yielded = false;
        self.gathering = None;

        Poll::Ready(Some(Ok(Frame::data(mem::take(&mut self.joined).into()))))
    }

    // Passes `item` on after the joined chunks.
    fn pass(&mut self, item: Item) -> Poll<Item> {
        if self.joined.is_empty() {
            return Poll::Ready(item);
        }

        self.next = Some(item);

        self.pass_joined()
    }
}

impl HttpBody for RequestBody {
    type Data = Bytes;
    type Error = Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Item> {
        let this = &mut *self;
        // hyper sends 100 Continue when the body is first read.
        this.client_waits = false;
        if let Some(item) = this.next.take() {
            return Poll::Ready(item);
        }

        loop {
            let frame = match Pin::new(&mut this.inner).poll_frame(cx) {
                Poll::Ready(Some(Ok(frame))) => frame,
                Poll::Ready(end) => {
                    match end {
                        // A body must not be polled again after its end, and there is nothing
                        // of it to give back.
                        None => this.inner = Body::empty(),
                        Some(_) => this.failed = true,
                    }

                    return this.pass(end);
                },
                Poll::Pending if this.joined.is_empty() => return Poll::Pending,
                Poll::Pending => return this.pass_or_wait(cx),
            };

            let chunk = match frame.into_data() {
                Ok(chunk) => chunk,
                Err(trailers) => return this.pass(Some(Ok(trailers))),
            };

            this.yielded = false;
            let only_chunk = this.joined.is_empty() && this.inner.is_end_stream();
            if only_chunk || chunk.len() >= ENOUGH_BYTES {
                return this.pass(Some(Ok(Frame::data(chunk))));
            }

            this.joined.extend_from_slice(&chunk);
            if this.joined.len() >= ENOUGH_BYTES {
                return this.pass_joined();
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.joined.is_empty() && self.next.is_none() && self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        let mut held = self.joined.len() as u64;
        if let Some(Some(Ok(frame))) = &self.next {
            held += frame.data_ref().map_or(0, |chunk| chunk.len() as u64);
        }

        let inner = self.inner.size_hint();
        let mut hint = SizeHint::new();
        hint.set_lower(inner.lower().saturating_add(held));
        if let Some(upper) = inner.upper() {
            hint.set_upper(upper.saturating_add(held));
        }

        hint
    }
}

impl Drop for RequestBody {
    fn drop(&mut self) {
        if (self.failed || !self.inner.is_end_stream())
            && let Some(unread) = self.unread.take()
        {
            // A client that waits for 100 Continue has sent nothing to read.
            let readable = !self.failed && !self.client_waits;
            // Nobody waits for the rest once the response exists.
            let _ = unread.send(readable.then(|| mem::take(&mut self.inner)));
        }
    }
}

// Returns whether hyper holds back the body until it has sent 100 Continue. It does so over
// HTTP/1.1 when the last `Expect` header asks for it.
fn waits_for_continue(version: Version, headers: &HeaderMap) -> bool {
    version == Version::HTTP_11
        && headers
            .get_all(header::EXPECT)
            .iter()
            .next_back()
            .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"100-continue"))
}
