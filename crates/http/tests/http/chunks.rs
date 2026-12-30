use std::{
    io,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    task::{Context, Poll, Waker, ready},
    thread,
    time::Duration,
};

use axum::{
    Router,
    body::{Body, Bytes, HttpBody},
    extract::Request,
    http::HeaderMap,
    routing::post,
};
use futures_util::{StreamExt, stream};
use http_body::{Frame, SizeHint};
use http_body_util::{BodyExt, StreamBody};
use kelson_http::{Http, lifecycle::Lifecycle};
use tokio::{runtime, sync::mpsc, time};

use super::support::{answered, send};

// A reader that keeps small chunks until the end takes many times the length of the body in
// memory. A large chunk or a body of one chunk reaches the handler without a copy.
#[tokio::test]
async fn small_chunks_are_released_while_the_body_is_read() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let live = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let seen = live.clone();
    // The answer is the number of chunks still live in the handler and the length.
    let routes = Router::new().route(
        "/",
        post(move |request: Request| async move {
            let body = request.into_body().collect().await.unwrap();

            format!("{} {}", seen.load(SeqCst), body.to_bytes().len())
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());
    let body = |length: usize, count: usize| {
        let (live, most) = (live.clone(), most.clone());

        Body::from_stream(stream::iter(0..count).map(move |_| {
            most.fetch_max(live.fetch_add(1, SeqCst) + 1, SeqCst);
            let (bytes, live) = (vec![b'a'; length], live.clone());

            Ok::<_, io::Error>(Bytes::from_owner(Chunk { bytes, live }))
        }))
    };

    let small = send(&router, "/", body(1, 10_000)).await;
    assert_eq!(small.body(), "0 10000");
    assert_eq!(most.load(SeqCst), 1);

    let large = send(&router, "/", body(4096, 3)).await;
    assert_eq!(large.body(), "3 12288");

    live.fetch_add(1, SeqCst);
    let (bytes, live) = (b"ab".to_vec(), live.clone());
    let single = Body::from(Bytes::from_owner(Chunk { bytes, live }));
    assert_eq!(send(&router, "/", single).await.body(), "1 2");
}

#[tokio::test]
async fn joined_chunks_keep_the_order_of_the_body() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    // The answer lists the frames that the handler gets.
    let routes = Router::new().route(
        "/",
        post(|request: Request| async move {
            let mut body = request.into_body();
            let mut frames = Vec::new();

            loop {
                let left = body.size_hint().lower();
                let Some(frame) = body.frame().await else {
                    break frames.join(" ");
                };

                frames.push(match frame {
                    Ok(frame) => match frame.into_data() {
                        Ok(chunk) => {
                            assert!(left == 0 || left >= chunk.len() as u64);

                            format!("{}{}", chunk[0] as char, chunk.len())
                        },
                        Err(_) => "trailers".to_owned(),
                    },
                    Err(_) => "error".to_owned(),
                });
            }
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());
    let data = |byte: u8, length: usize| Some(Ok(Frame::data(Bytes::from(vec![byte; length]))));
    let trailers = || Some(Ok(Frame::trailers(HeaderMap::new())));
    let broken = || Some(Err(io::Error::other("broken")));

    // `None` stands for a moment without a chunk.
    for (frames, expected) in [
        (vec![data(b'a', 1), data(b'a', 2), data(b'a', 0)], "a3"),
        (
            vec![data(b'a', 1), data(b'b', 5000), data(b'c', 1)],
            "a1 b5000 c1",
        ),
        (
            vec![data(b'a', 4000), data(b'a', 4000), data(b'b', 1)],
            "a8000 b1",
        ),
        (vec![data(b'a', 1), trailers()], "a1 trailers"),
        (vec![data(b'a', 1), broken()], "a1 error"),
        // One moment is enough for the connection to hand over its next chunk.
        (vec![data(b'a', 1), None, data(b'a', 1)], "a2"),
        // Each chunk that arrives earns another moment.
        (
            vec![data(b'a', 1), None, data(b'a', 1), None, data(b'a', 1)],
            "a3",
        ),
        // Two mean that nothing has arrived, so the handler gets what there is.
        (vec![data(b'a', 1), None, None, data(b'b', 1)], "a1 b1"),
        (vec![], ""),
    ] {
        let mut frames = frames.into_iter();
        let frames = stream::poll_fn(move |cx| match frames.next() {
            Some(Some(frame)) => Poll::Ready(Some(frame)),
            Some(None) => {
                cx.waker().wake_by_ref();

                Poll::Pending
            },
            None => Poll::Ready(None),
        });
        let response = send(&router, "/", Body::new(StreamBody::new(frames))).await;
        assert_eq!(response.body(), expected);
    }

    // The end of the body does not hide chunks that are still held.
    let many = (0..4097).filter_map(move |_| data(b'a', 1));
    let response = send(&router, "/", Body::new(StreamBody::new(stream::iter(many)))).await;
    assert_eq!(response.body(), "a4096 a1");
}

// A reader keeps every chunk that it gets, so chunks that keep arriving one at a time take
// many times the length of the body. After many of them, the body waits a moment for more.
#[tokio::test(start_paused = true)]
async fn short_chunks_are_gathered_after_many_were_passed_on() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let (got, mut received) = mpsc::unbounded_channel();
    // The answer is the number of chunks and the length of the last one.
    let routes = Router::new().route(
        "/",
        post(move |request: Request| {
            let got = got.clone();

            async move {
                let mut body = request.into_body();
                let (mut chunks, mut last) = (0, 0);
                while let Some(frame) = body.frame().await {
                    last = frame.unwrap().into_data().unwrap().len();
                    chunks += 1;
                    // Only the second request below waits for this.
                    let _ = got.send(());
                }

                format!("{chunks} {last}")
            }
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());

    // Two moments without a chunk come before each one.
    let mut polls = 0;
    let sparse = stream::poll_fn(move |cx| {
        polls += 1;
        if polls % 3 != 0 {
            cx.waker().wake_by_ref();

            return Poll::Pending;
        }

        Poll::Ready((polls <= 3 * 3000).then_some(Ok::<_, io::Error>("a")))
    });
    let response = answered(send(&router, "/", Body::from_stream(sparse))).await;
    assert_eq!(response.body(), "1025 1976");
    while received.try_recv().is_ok() {}

    // Each chunk is sent only once the handler has the one before it.
    let (chunks, mut sent) = mpsc::channel::<io::Result<&str>>(1);
    let body = Body::from_stream(stream::poll_fn(move |cx| sent.poll_recv(cx)));
    let sender = async {
        let start = time::Instant::now();
        let mut prompt = Duration::MAX;
        for chunk in 1..=1034 {
            chunks.send(Ok("a")).await.unwrap();
            received.recv().await.unwrap();
            if chunk == 1024 {
                prompt = start.elapsed();
            }
        }

        drop(chunks);

        (prompt, start.elapsed())
    };

    let request = send(&router, "/", body);
    let (response, (prompt, all)) = answered(async { tokio::join!(request, sender) }).await;
    assert_eq!(response.body(), "1034 1");
    // The first chunks are not held back, and each later one only for a millisecond, which
    // the timer may round up to two.
    assert_eq!(prompt, Duration::ZERO);
    let waits = Duration::from_millis(10)..=Duration::from_millis(20);
    assert!(waits.contains(&all), "{all:?}");
}

// An application may hand the body to a thread of its own, which may be outside Tokio or run a
// runtime without timers.
#[tokio::test]
async fn a_body_read_away_from_its_runtime_is_passed_on_without_waiting() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    // Each answer is the number of chunks that the thread gets.
    let routes = Router::new()
        .route(
            "/no-runtime",
            post(|request: Request| async move {
                let mut body = request.into_body();
                let reader = thread::spawn(move || {
                    let mut context = Context::from_waker(Waker::noop());
                    let mut chunks = 0;

                    loop {
                        match Pin::new(&mut body).poll_frame(&mut context) {
                            Poll::Ready(Some(_)) => chunks += 1,
                            Poll::Ready(None) => break chunks.to_string(),
                            Poll::Pending => {},
                        }
                    }
                });

                reader.join().unwrap()
            }),
        )
        .route(
            "/no-timers",
            post(|request: Request| async move {
                let mut body = request.into_body();
                let reader = thread::spawn(move || {
                    let runtime = runtime::Builder::new_current_thread().build().unwrap();

                    runtime.block_on(async {
                        let mut chunks = 0;
                        while body.frame().await.is_some() {
                            chunks += 1;
                        }

                        chunks.to_string()
                    })
                });

                reader.join().unwrap()
            }),
        );
    let router = Http::new(routes).into_router(lifecycle.handle());

    for path in ["/no-runtime", "/no-timers"] {
        // Two moments without a chunk come before each one.
        let mut polls = 0;
        let sparse = stream::poll_fn(move |cx| {
            polls += 1;
            if polls % 3 != 0 {
                cx.waker().wake_by_ref();

                return Poll::Pending;
            }

            Poll::Ready((polls <= 3 * 2000).then_some(Ok::<_, io::Error>("a")))
        });
        let response = send(&router, path, Body::from_stream(sparse)).await;
        assert_eq!(response.body(), "2000", "{path}");
    }
}

#[tokio::test]
async fn chunks_held_back_still_count_as_to_come() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    // The answer lists the length and end that the body states before each frame.
    let routes = Router::new().route(
        "/",
        post(|request: Request| async move {
            let mut body = request.into_body();
            let mut states = Vec::new();

            loop {
                let left = body.size_hint().exact().unwrap();
                states.push(format!("{left} {}", body.is_end_stream()));
                if body.frame().await.is_none() {
                    break states.join(", ");
                }
            }
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());
    let chunks = [1, 5000].map(|len| Ok::<_, io::Error>(Frame::data(Bytes::from(vec![b'a'; len]))));
    let body = Announced {
        inner: StreamBody::new(stream::iter(chunks)),
        left: 5001,
    };

    // The second chunk arrives with the first and is held back until the next frame.
    let response = send(&router, "/", Body::new(body)).await;
    assert_eq!(response.body(), "5001 false, 5000 false, 0 true");
}

// A chunk that counts as live until the last view of its bytes is dropped.
struct Chunk {
    bytes: Vec<u8>,
    live: Arc<AtomicUsize>,
}

impl AsRef<[u8]> for Chunk {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

impl Drop for Chunk {
    fn drop(&mut self) {
        self.live.fetch_sub(1, SeqCst);
    }
}

// A body that states the length still to come, as one with `Content-Length` does.
struct Announced<B> {
    inner: B,
    left: u64,
}

impl<B: HttpBody<Data = Bytes> + Unpin> HttpBody for Announced<B> {
    type Data = Bytes;
    type Error = B::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, B::Error>>> {
        let frame = ready!(Pin::new(&mut self.inner).poll_frame(cx));
        if let Some(Ok(frame)) = &frame
            && let Some(chunk) = frame.data_ref()
        {
            self.left -= chunk.len() as u64;
        }

        Poll::Ready(frame)
    }

    fn is_end_stream(&self) -> bool {
        self.left == 0
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left)
    }
}
