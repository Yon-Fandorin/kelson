//! Checks the settings that read or limit the body of a response.

use std::{
    error::Error as _,
    iter,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use http_body_util::LengthLimitError;
use kelson_http_client::{
    Attempt, Auth, Error, HttpClient, HttpClientBuilder, Resend, SendHandler, SseStream, Token,
    TokenSource,
    http::{HeaderMap, StatusCode},
    reqwest::Response,
};
use serde_json::{Value, json};
use tokio::time::{Instant, timeout};

use crate::support::{Reply, Server, secret};

// Reads the answers of an API like that of Slack.
fn status(status: StatusCode, _: &HeaderMap, body: &[u8]) -> StatusCode {
    let answer: Value = serde_json::from_slice(body).unwrap_or_default();
    match answer["error"].as_str() {
        Some("token_expired") => StatusCode::UNAUTHORIZED,
        Some("ratelimited") => StatusCode::TOO_MANY_REQUESTS,
        Some(_) => StatusCode::BAD_REQUEST,
        None => status,
    }
}

fn counting(url: &str, count: &Arc<AtomicUsize>) -> HttpClientBuilder {
    let count = Arc::clone(count);
    let tokens = TokenSource::builder(move |_| {
        let number = count.fetch_add(1, Ordering::SeqCst) + 1;
        async move { Ok(Token::new(secret(&format!("t{number}")))) }
    });
    HttpClient::builder(url, tokens.build()).status_from_body(status)
}

#[tokio::test]
async fn a_token_that_a_body_refuses_is_renewed_and_the_request_sent_again() {
    let api = Server::start(|request, _| {
        if request.header("authorization") == Some("Bearer t2") {
            Reply::json(json!({"ok": true, "text": "hi"})).header("x-kept", 1)
        } else {
            Reply::json(json!({"ok": false, "error": "token_expired"}))
        }
    })
    .await;
    let count = Arc::default();
    let client = counting(&api.url, &count).build().unwrap();
    let response = client.post("/chat.post").send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.url().as_str(), format!("{}/chat.post", api.url));
    assert_eq!(response.headers()["x-kept"], "1");
    let answer: Value = response.json().await.unwrap();
    assert_eq!(answer["text"], "hi");
    assert_eq!((api.count(), count.load(Ordering::SeqCst)), (2, 2));
}

#[tokio::test]
async fn never_still_means_once_but_the_next_request_has_a_new_token() {
    let api = Server::start(|_, _| Reply::json(json!({"error": "token_expired"}))).await;
    let count = Arc::default();
    let client = counting(&api.url, &count).build().unwrap();
    for sent in [1, 2] {
        let request = client.post("/order").resend(Resend::Never);
        assert_eq!(request.send().await.unwrap().status(), 401);
        assert_eq!((api.count(), count.load(Ordering::SeqCst)), (sent, sent));
    }
}

#[tokio::test]
async fn other_failures_in_a_body_act_like_their_status() {
    for (error, resend, status, sent) in [
        ("ratelimited", Resend::EvenIfProcessed, 429, 3),
        ("ratelimited", Resend::IfNotProcessed, 429, 1),
        ("no_such_channel", Resend::EvenIfProcessed, 400, 1),
    ] {
        let body = json!({ "error": error });
        let api = Server::start(move |_, _| Reply::json(&body).header("retry-after", 0)).await;
        let client = counting(&api.url, &Arc::default()).build().unwrap();
        let response = client.post("/").resend(resend).send().await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(api.count(), sent, "{error}");
        let failure = response.error_for_status_ref().unwrap_err();
        assert!(!Error::from(failure).to_string().contains(error));
        // The application can still read why.
        assert!(response.text().await.unwrap().contains(error));
    }
}

#[tokio::test]
async fn a_body_that_breaks_off_is_an_error_unless_the_status_already_is_one() {
    for (status, sent) in [(200, 1), (302, 1), (503, 3)] {
        let api = Server::start(move |_, _| Reply {
            status,
            cut: true,
            ..Reply::json(json!({"ok": true})).header("retry-after", 0)
        })
        .await;
        let client = counting(&api.url, &Arc::default()).build().unwrap();
        let result = client.get("/").send().await;
        if status == 503 {
            let response = result.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()["retry-after"], "0");
            assert!(response.bytes().await.is_err());
        } else {
            let error = result.unwrap_err();
            assert!(error.is_transient(), "{status}: {error:?}");
            assert!(format!("{error:?}").contains(&api.url), "{error:?}");
        }
        assert_eq!(api.count(), sent);
    }
}

#[tokio::test]
async fn a_media_type_with_the_same_prefix_as_an_event_stream_still_has_a_limit() {
    let api = Server::start(|_, _| {
        Reply::new(200)
            .header("content-type", "text/event-stream-backup")
            .body("too long")
    })
    .await;
    let client = HttpClient::builder(&api.url, Auth::none())
        .max_response_bytes(3)
        .build()
        .unwrap();
    let response = client.get("/").send().await.unwrap();
    let error = Error::from(response.bytes().await.unwrap_err());
    assert!(!error.is_transient(), "{error:?}");
}

#[tokio::test]
async fn a_stream_of_events_is_neither_collected_nor_limited() {
    let api = Server::start(|_, _| Reply {
        // The answer never ends in time, so a client that collects it would hang.
        cut: true,
        stall: Duration::from_secs(30),
        ..Reply::new(200)
            .header("content-type", "Text/Event-Stream; charset=utf-8")
            .body(format!(
                "data: {{\"error\":\"token_expired\"}}\n\n:{}",
                " ".repeat(200)
            ))
    })
    .await;
    let builder = counting(&api.url, &Arc::default()).max_response_bytes(20);
    let response = builder.build().unwrap().get("/").send().await.unwrap();
    assert_eq!(response.status(), 200);
    let event = SseStream::new(response, 1000)
        .recv()
        .await
        .unwrap()
        .unwrap();
    assert_eq!(event.data.as_deref(), Some(r#"{"error":"token_expired"}"#));
}

#[tokio::test]
async fn a_body_over_the_limit_stops_and_is_not_worth_another_try() {
    let api = Server::start(|request, _| {
        // The server does not send the end, so the client has to stop before it.
        let cut = request.path == "/long";
        Reply {
            cut,
            stall: Duration::from_secs(30),
            ..Reply::new(200).body("x".repeat(if cut { 100_000 } else { 1000 }))
        }
    })
    .await;
    for judging in [false, true] {
        let mut builder = HttpClient::builder(&api.url, Auth::none()).max_response_bytes(1000);
        if judging {
            builder = builder.status_from_body(status);
        }
        let client = builder.build().unwrap();
        let read = async |path| Ok::<_, Error>(client.get(path).send().await?.text().await?);
        assert_eq!(read("/exact").await.unwrap().len(), 1000);
        let error = read("/long").await.unwrap_err();
        assert!(!error.is_transient(), "{error:?}");
        let mut causes = iter::successors(error.source(), |&error| error.source());
        assert!(
            causes.any(|cause| cause.is::<LengthLimitError>()),
            "{error:?}"
        );
    }
}

// The status says more than the body that is too long.
#[tokio::test]
async fn an_error_status_with_a_body_over_the_limit_keeps_its_status() {
    let api = Server::start(|_, _| Reply::new(404).body("x".repeat(1001))).await;
    let client = HttpClient::builder(&api.url, Auth::none())
        .max_response_bytes(1000)
        .status_from_body(status)
        .build()
        .unwrap();
    let response = client.get("/").send().await.unwrap();
    assert_eq!(response.status(), 404);
    assert!(response.bytes().await.is_err());
}

#[tokio::test]
async fn a_stalled_refusal_keeps_its_status_and_retry_after() {
    let api = Server::start(|_, _| Reply {
        cut: true,
        stall: Duration::from_secs(60),
        ..Reply::new(429).body("x").header("retry-after", 7)
    })
    .await;
    let client = HttpClient::builder(&api.url, Auth::none())
        .status_from_body(|status, _, body| {
            assert!(body.is_empty());
            status
        })
        .build()
        .unwrap();
    let start = Instant::now();
    let response = timeout(Duration::from_secs(8), client.post("/").send())
        .await
        .unwrap()
        .unwrap();
    assert!(start.elapsed() >= Duration::from_secs(5));
    assert_eq!(response.status(), 429);
    assert_eq!(response.headers()["retry-after"], "7");
    assert_eq!(response.content_length(), Some(1));
}

#[tokio::test]
async fn a_preview_preserves_the_response_even_when_it_exceeds_the_limit() {
    for size in [0, 65536, 65537, 200_000] {
        let text = "x".repeat(size);
        let api = Server::start({
            let text = text.clone();
            move |_, _| {
                Reply::new(429)
                    .body(&text)
                    .header("x-key", "answer")
                    .header("content-type", "text/event-stream")
            }
        })
        .await;
        let client = HttpClient::builder(&api.url, Auth::none())
            .max_response_bytes(1)
            .status_from_body(|_, _, _| panic!("event stream"))
            .build()
            .unwrap();
        let mut called = false;
        let response = client
            .post("/generate")
            .send_with(|attempt| {
                called = true;
                assert!(attempt.body() == (size <= 65536).then_some(text.as_bytes()));
                None
            })
            .await
            .unwrap();
        assert!(called);
        assert_eq!(response.status(), 429);
        assert_eq!(response.url().as_str(), format!("{}/generate", api.url));
        assert_eq!(response.headers()["x-key"], "answer");
        assert_eq!(response.content_length(), Some(size as u64));
        assert_eq!(response.text().await.unwrap(), text);
    }
}

#[tokio::test]
async fn the_application_sees_the_adjusted_status_and_the_same_body() {
    #[derive(Default)]
    struct Seen {
        status: Option<StatusCode>,
        adjusted: Option<StatusCode>,
        size: Option<usize>,
    }

    impl SendHandler for Seen {
        fn on_response(&mut self, _: usize, response: &Response) {
            self.status = Some(response.status());
        }

        fn retry(&mut self, attempt: &Attempt<'_>) -> Option<Duration> {
            self.adjusted = attempt.status();
            self.size = attempt.body().map(<[u8]>::len);
            None
        }
    }

    for size in [8, 65537] {
        let api = Server::start(move |_, _| Reply::new(200).body("a".repeat(size))).await;
        let client = HttpClient::builder(&api.url, Auth::none())
            .status_from_body(move |_, _, body| {
                assert_eq!(body.len(), size);
                StatusCode::BAD_REQUEST
            })
            .build()
            .unwrap();
        let mut seen = Seen::default();
        let response = client.get("/").send_with_handler(&mut seen).await.unwrap();
        assert_eq!(seen.status, Some(StatusCode::OK));
        assert_eq!(seen.adjusted, Some(StatusCode::BAD_REQUEST));
        assert_eq!(seen.size, (size == 8).then_some(8));
        assert_eq!(response.text().await.unwrap(), "a".repeat(size));
    }
}

#[tokio::test]
async fn a_preview_replays_the_prefix_and_read_error_even_after_a_timeout() {
    for stall in [0, 6] {
        let api = Server::start(move |_, _| Reply {
            cut: true,
            stall: Duration::from_secs(stall),
            ..Reply::new(400).body("abcdefgh")
        })
        .await;
        let client = HttpClient::new(&api.url, Auth::none()).unwrap();
        let start = Instant::now();
        let mut called = false;
        let mut response = client
            .get("/")
            .send_with(|attempt| {
                called = true;
                assert!(attempt.body().is_none());
                assert!(attempt.error().is_none());
                None
            })
            .await
            .unwrap();
        assert!(called);
        if stall > 0 {
            assert!((5..6).contains(&start.elapsed().as_secs()));
        }
        assert_eq!(response.content_length(), Some(8));
        assert_eq!(response.chunk().await.unwrap().unwrap(), "abcd");
        assert_eq!(response.content_length(), Some(4));
        assert!(response.chunk().await.is_err());
    }
}

#[tokio::test]
async fn successful_responses_and_redirects_stream_without_a_retry_decision() {
    for status in [200, 302, 503] {
        let api = Server::start(move |_, _| Reply {
            cut: true,
            stall: Duration::from_secs(30),
            ..Reply::new(status).body("abcd")
        })
        .await;
        let client = HttpClient::new(&api.url, Auth::none()).unwrap();
        let read = async {
            let request = client.post("/");
            let mut response = if status == 503 {
                request.send().await
            } else {
                request.send_with(|_| panic!("unexpected decision")).await
            }
            .unwrap();
            assert_eq!(response.chunk().await.unwrap().unwrap(), "ab");
        };
        timeout(Duration::from_secs(2), read).await.unwrap();
    }
}

#[cfg(feature = "http2")]
#[tokio::test]
async fn a_preview_preserves_trailers_and_an_unknown_length() {
    use h2::server;
    use http_body_util::BodyExt;
    use kelson_http_client::{http, reqwest::Body};
    use tokio::net::TcpListener;

    for (status, judge) in [(400, false), (400, true), (200, true)] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let client = HttpClient::builder(format!("http://{address}"), Auth::none())
            .configure(|http| http.no_proxy().http2_prior_knowledge());
        let client = if judge {
            client.status_from_body(|_, _, body| {
                assert_eq!(body, b"bad");
                StatusCode::BAD_REQUEST
            })
        } else {
            client
        }
        .build()
        .unwrap();
        tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut connection = server::handshake(socket).await.unwrap();
            let (_, mut reply) = connection.accept().await.unwrap().unwrap();
            let head = http::Response::builder().status(status).body(()).unwrap();
            let mut stream = reply.send_response(head, false).unwrap();
            stream.send_data("bad".into(), false).unwrap();
            let mut trailers = HeaderMap::new();
            trailers.insert("x-id", "end".parse().unwrap());
            stream.send_trailers(trailers).unwrap();
            connection.accept().await;
        });
        let response = client
            .get("/")
            .send_with(|attempt| {
                assert_eq!(attempt.body(), Some(b"bad".as_slice()));
                None
            })
            .await
            .unwrap();
        assert_eq!(response.content_length(), None);
        let body = Body::from(response).collect().await.unwrap();
        assert_eq!(body.trailers().unwrap()["x-id"], "end");
        assert_eq!(body.to_bytes(), "bad");
    }
}
