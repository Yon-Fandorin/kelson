//! Checks how server-sent events are read.

use std::time::Duration;

use kelson_http_client::{Auth, Error, HttpClient, SseDecoder, SseError, SseEvent, SseStream};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::{advance, pause, resume},
};

use crate::support::{Reply, Server};

type Fields<'a> = (
    Option<&'a str>,
    Option<&'a str>,
    Option<&'a str>,
    Option<u64>,
);

// Returns event, data, id and retry.
fn fields(event: &SseEvent) -> Fields<'_> {
    (
        event.event.as_deref(),
        event.data.as_deref(),
        event.id.as_deref(),
        event
            .retry
            .map(|retry| retry.as_millis().try_into().unwrap()),
    )
}

fn data(text: &str) -> Fields<'_> {
    (None, Some(text), None, None)
}

// Reads the text at once, byte by byte and in parts of three, which must make no difference.
fn read(text: &[u8], limit: usize) -> Vec<Result<SseEvent, SseError>> {
    let mut whole = SseDecoder::new(limit);
    let events = whole.push(text);
    for size in [1, 3] {
        let mut decoder = SseDecoder::new(limit);
        let parts: Vec<_> = text
            .chunks(size)
            .flat_map(|part| decoder.push(part))
            .collect();
        assert_eq!(parts, events, "in parts of {size}");
    }
    events
}

#[test]
fn the_rules_of_the_standard_hold() {
    let cases: &[(&str, &[Fields<'_>])] = &[
        ("data: a\n\n", &[data("a")]),
        ("data: a\r\n\r\n", &[data("a")]),
        ("data: a\r\r", &[data("a")]),
        ("data: a\r\rdata: b\n\n", &[data("a"), data("b")]),
        ("data: a\r\n\ndata: b\n\r\n", &[data("a"), data("b")]),
        // The two bytes of a line end must not count as a blank line.
        (
            "event: x\r\nid: 1\r\ndata: a\r\n\r\n",
            &[(Some("x"), Some("a"), Some("1"), None)],
        ),
        ("\u{feff}data: a\n\n", &[data("a")]),
        // Only the first line can have a byte order mark.
        ("data: a\n\n\u{feff}data: b\n\n", &[data("a")]),
        ("data: 한글\ndata: b\ndata\n\n", &[data("한글\nb\n")]),
        ("data:a\n\ndata:  a\n\n", &[data("a"), data(" a")]),
        ("data\n\ndata:\n\n", &[data(""), data("")]),
        (
            "event: ping\nid: 7\nretry: 1500\ndata: x\n\n",
            &[(Some("ping"), Some("x"), Some("7"), Some(1500))],
        ),
        // An event without data is told apart from one with empty data.
        (
            "event: ping\n\nid\n\n",
            &[
                (Some("ping"), None, None, None),
                (None, None, Some(""), None),
            ],
        ),
        // The fields of one event do not reach the next.
        (
            "id: 1\ndata: a\n\ndata: b\n\n",
            &[(None, Some("a"), Some("1"), None), data("b")],
        ),
        (
            "id: a\0b\nretry: 1s\nretry: +1\nretry:\nData: x\nother: y\ndata: a\n\n",
            &[data("a")],
        ),
        (": comment\n\n:\n\nother\n\n\n\n", &[]),
        (": comment\ndata: a\n: comment\n\n", &[data("a")]),
        // Nothing after the last blank line is an event.
        ("data: a\n\ndata: b\n", &[data("a")]),
        ("", &[]),
    ];
    for (text, expected) in cases {
        let events: Result<Vec<_>, _> = read(text.as_bytes(), 1000).into_iter().collect();
        let events = events.unwrap();
        assert_eq!(
            events.iter().map(fields).collect::<Vec<_>>(),
            *expected,
            "{text:?}"
        );
    }
}

#[test]
fn an_error_comes_after_the_events_before_it_and_ends_the_stream() {
    for (text, error) in [
        (
            &b"data: a\n\ndata: \xff\n\ndata: b\n\n"[..],
            SseError::InvalidUtf8,
        ),
        (
            b"data: a\n\ndata: 0123456789\n\ndata: b\n\n",
            SseError::TooLarge,
        ),
        // The size of an event is that of all its lines, and a line need not end.
        (b"data: a\n\ndata: 01\ndata: 01\n\n", SseError::TooLarge),
        (b"data: a\n\ndata: 0123456789", SseError::TooLarge),
        (b"data: a\n\n:0123456789012345", SseError::TooLarge),
    ] {
        let events = read(text, 15);
        assert_eq!(events.len(), 2, "{events:?}");
        assert_eq!(fields(events[0].as_ref().unwrap()), data("a"));
        assert_eq!(events[1], Err(error));
    }
    // Comments that end keep a connection alive as long as they like.
    let text = ": keep-alive\n".repeat(100) + "data: a\n\n";
    assert_eq!(read(text.as_bytes(), 15).len(), 1);
}

#[test]
fn an_event_is_there_as_soon_as_its_blank_line_is() {
    let mut decoder = SseDecoder::new(100);
    assert!(decoder.push(b"data: a\r").is_empty());
    assert_eq!(decoder.push(b"\r").len(), 1);
    assert!(decoder.push(b"\ndata: b").is_empty());
    assert_eq!(decoder.push(b"\r\n\r").len(), 1);
}

#[tokio::test]
async fn a_response_is_read_to_its_end() {
    let api = Server::start(|request, _| {
        assert_eq!(request.method, "POST");
        let text = "event: delta\ndata: a\n\ndata: b\n\ndata: half";
        Reply::new(200)
            .header("content-type", "text/event-stream")
            .body(text)
    })
    .await;
    let client = HttpClient::new(&api.url, Auth::none()).unwrap();
    let response = client.post("/").send().await.unwrap();
    let mut events = SseStream::new(response, 100);
    let first = events.recv().await.unwrap().unwrap();
    assert_eq!(fields(&first), (Some("delta"), Some("a"), None, None));
    assert_eq!(fields(&events.recv().await.unwrap().unwrap()), data("b"));
    for _ in 0..2 {
        assert_eq!(events.recv().await.unwrap(), None);
    }
}

#[tokio::test]
async fn a_broken_stream_ends_with_an_error() {
    for (body, is_transient) in [
        ("data: a\n\ndata: b\n\ndata", true),
        (
            "data: a\n\ndata: 0123456789\n\ndata: a\n\ndata: 0123456789\n\n",
            false,
        ),
    ] {
        let api = Server::start(move |_, _| Reply {
            cut: true,
            ..Reply::new(200).body(body)
        })
        .await;
        let client = HttpClient::new(&api.url, Auth::none()).unwrap();
        let mut events = SseStream::new(client.get("/").send().await.unwrap(), 12);
        let first = events.recv().await.unwrap().unwrap();
        assert_eq!(fields(&first), data("a"));
        let error = events.recv().await.unwrap_err();
        assert_eq!(
            matches!(error, Error::Sse(SseError::TooLarge)),
            !is_transient
        );
        assert_eq!(error.is_transient(), is_transient, "{error:?}");
        assert_eq!(events.recv().await.unwrap(), None);
    }
}

#[tokio::test]
async fn processing_an_event_does_not_count_towards_the_next_read_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = BufReader::new(stream);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(socket.read_line(&mut headers).await.unwrap(), 0);
        }
        let reply = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: a\n\n";
        socket.write_all(reply).await.unwrap();
        socket
    });
    let client = HttpClient::new(url, Auth::none()).unwrap();
    let mut events = SseStream::new(client.get("/").send().await.unwrap(), 100);
    let mut socket = server.await.unwrap();
    assert_eq!(fields(&events.recv().await.unwrap().unwrap()), data("a"));

    // Advance time only between reads, with no socket I/O pending in the test.
    pause();
    advance(Duration::from_secs(60)).await;
    resume();
    socket.write_all(b"data: b\n\n").await.unwrap();
    assert_eq!(fields(&events.recv().await.unwrap().unwrap()), data("b"));
}

#[tokio::test]
async fn a_silent_stream_times_out_once() {
    let api = Server::start(|_, _| Reply {
        cut: true,
        stall: Duration::from_secs(30),
        ..Reply::new(200).body("data: a\n\n         ")
    })
    .await;
    let client = HttpClient::builder(&api.url, Auth::none())
        .configure(|http| http.read_timeout(Duration::from_secs(2)))
        .build()
        .unwrap();
    let mut events = SseStream::new(client.get("/").send().await.unwrap(), 100);
    assert!(events.recv().await.unwrap().is_some());
    let error = events.recv().await.unwrap_err();
    assert!(
        matches!(&error, Error::Request(cause) if cause.is_timeout()),
        "{error:?}"
    );
    assert!(error.is_transient(), "{error:?}");
    assert_eq!(events.recv().await.unwrap(), None);
}
