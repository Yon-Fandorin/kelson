use std::{
    collections::VecDeque,
    future::{Future, pending},
    pin::pin,
    sync::Arc,
    time::Duration,
};

use kelson_jsonrpc::{
    Connection, ConnectionError, extension,
    serde_json::{Value, json},
    websocket::Connector,
};
use tokio::{
    sync::{oneshot, watch},
    time::{Instant, sleep, timeout},
};

use super::{
    example::{
        ATTEMPT_LIMIT, App, ConnectError, Cursor, Failure, KEEP_ALIVE, MAX_DELAY, MAX_RETRY_AFTER,
        MIN_DELAY, PING_INTERVAL, STABLE_AFTER, follow,
    },
    feed::SESSION_EXPIRY,
    server::{Fault, LATE, Server},
};

// Far longer than any test needs, on the paused clock.
const RUN_LIMIT: Duration = Duration::from_secs(4 * 3600);

// JSON-RPC code of an error whose kind is `Unavailable`.
const UNAVAILABLE: i64 = 14;

// JSON-RPC code of an error whose kind is `ResourceExhausted`.
const RESOURCE_EXHAUSTED: i64 = 8;

// How far a timer can fire after its time.
const TICK: Duration = Duration::from_millis(1);

#[tokio::test(start_paused = true)]
async fn receives_the_events_of_the_time_without_a_connection() {
    let server = Server::start();
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    server.append(1, 2);

    run(&mut app, &mut cursor, async {
        server.arrived("ack 2").await;
        server.cut().await;
        server.append(3, 5);
        server.arrived("ack 5").await;
    })
    .await
    .unwrap();

    assert_eq!(app.processed, [1, 2, 3, 4, 5]);
    assert_eq!(cursor.seq, 5);
    assert_eq!(
        server.received(),
        [
            "initialize",
            "subscribe 0",
            "ack 1",
            "ack 2",
            "resume",
            "ack 3",
            "ack 4",
            "ack 5"
        ]
    );
    // The session is saved once, when its subscription exists.
    assert_eq!(app.saved.len(), 1);
    assert_eq!(app.saved[0].session, cursor.session);
    assert!(cursor.session.is_some());
}

#[tokio::test(start_paused = true)]
async fn an_expired_session_continues_after_the_saved_sequence() {
    let server = Server::start();
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    server.append(1, 2);

    run(&mut app, &mut cursor, async {
        server.arrived("ack 2").await;
        server.cut().await;
        server.expire();
        server.append(3, 4);
        server.arrived("ack 4").await;
    })
    .await
    .unwrap();

    assert_eq!(app.processed, [1, 2, 3, 4]);
    assert_eq!(
        server.received(),
        [
            "initialize",
            "subscribe 0",
            "ack 1",
            "ack 2",
            "resume",
            "initialize",
            "subscribe 2",
            "ack 3",
            "ack 4"
        ]
    );
    assert_eq!(app.saved.len(), 2);
    assert_ne!(app.saved[0].session, app.saved[1].session);
    // The refused session does not skip the wait before the next attempt.
    let times = server.attempts(3).await;
    assert_between(times[2] - times[1], 2 * MIN_DELAY, 4 * MIN_DELAY);
}

#[tokio::test(start_paused = true)]
async fn an_expired_session_whose_records_are_gone_returns_the_error() {
    let server = Server::start();
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    server.append(1, 2);

    let result = run(&mut app, &mut cursor, async {
        server.arrived("ack 2").await;
        server.cut().await;
        server.append(3, 5);
        server.expire();
        assert_eq!(server.prune(), 5);
        pending::<()>().await;
    })
    .await;

    let error = client_error(result);
    let ConnectionError::Remote(remote) = error else {
        panic!("{error:?}");
    };
    assert_eq!(remote.propagate().code, -32602);
    assert_eq!(app.processed, [1, 2]);
    assert_eq!(cursor.seq, 2);
    // It asks once for a new subscription and gives up, without more attempts.
    assert_eq!(
        server.received()[4..],
        ["resume", "initialize", "subscribe 2"]
    );
    assert_eq!(server.attempt_count(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_connection_lost_before_the_subscription_leaves_no_session_to_resume() {
    let server = Server::start();
    server.fail([Fault::BreakAt(extension::SUBSCRIBE)]);
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    server.append(1, 2);

    run(&mut app, &mut cursor, server.arrived("ack 2"))
        .await
        .unwrap();

    assert_eq!(app.processed, [1, 2]);
    assert_eq!(
        server.received(),
        [
            "initialize",
            "subscribe 0",
            "initialize",
            "subscribe 0",
            "ack 1",
            "ack 2"
        ]
    );
    assert_eq!(app.saved.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn takes_the_session_back_from_a_resume_that_arrived_late() {
    let server = Server::start();
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    server.append(1, 1);

    run(&mut app, &mut cursor, async {
        server.arrived("ack 1").await;
        server.fail([Fault::Late(extension::INITIALIZE)]);
        server.cut().await;
        // By now the request that the loop gave up has moved the session to its dead connection.
        sleep(2 * LATE).await;
        server.append(2, 4);
        server.arrived("ack 4").await;
    })
    .await
    .unwrap();

    assert_eq!(app.processed, [1, 2, 3, 4]);
    // The first `resume` is the one that arrives late. The connection of the second learns from a
    // ping that it has lost the session, and resumes it once more.
    assert_eq!(
        server.received()[3..7],
        ["resume", "resume", "kelson/ping", "resume"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_quiet_session_outlasts_an_abrupt_restart_of_the_server() {
    let server = Server::start();
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    server.append(1, 1);

    run(&mut app, &mut cursor, async {
        server.arrived("ack 1").await;
        server.append_unrelated(2, 9);
        sleep(2 * SESSION_EXPIRY).await;
        server.crash().await;
        server.prune();
        server.append(10, 10);
        server.arrived("ack 10").await;
    })
    .await
    .unwrap();

    assert_eq!(app.processed, [1, 10]);
    // The session was never replaced.
    assert_eq!(app.saved.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_waits_grow_while_connecting_fails() {
    let server = Server::start();
    server.always_fail(Fault::Unreachable);
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();

    run(&mut app, &mut cursor, async {
        server.attempts(10).await;
    })
    .await
    .unwrap();

    let times = server.attempts(10).await;
    let mut wait = MIN_DELAY;
    for pair in times.windows(2) {
        // Jitter adds up to the wait itself.
        assert_between(pair[1] - pair[0], wait, 2 * wait);
        wait = MAX_DELAY.min(2 * wait);
    }

    assert_eq!(wait, MAX_DELAY);
}

#[tokio::test(start_paused = true)]
async fn the_waits_start_over_only_after_a_connection_that_lasted() {
    let server = Server::start();
    server.fail([Fault::Unreachable; 3]);
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    server.append(1, 1);

    run(&mut app, &mut cursor, async {
        server.arrived("ack 1").await;
        sleep(STABLE_AFTER).await;
        let lasted = Instant::now();
        server.cut().await;
        let times = server.attempts(5).await;
        assert_between(times[4] - lasted, MIN_DELAY, 2 * MIN_DELAY);

        server.append(2, 2);
        server.arrived("ack 2").await;
        let short = Instant::now();
        server.cut().await;
        let times = server.attempts(6).await;
        assert_between(times[5] - short, 2 * MIN_DELAY, 4 * MIN_DELAY);
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn waits_as_long_as_the_server_asks_up_to_a_limit() {
    let server = Server::start();
    server.fail([
        Fault::Refused("503 Service Unavailable\r\nRetry-After: 7\r\n"),
        Fault::Refused("429 Too Many Requests\r\nRetry-After: 100000\r\n"),
    ]);
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    server.append(1, 1);

    run(&mut app, &mut cursor, server.arrived("ack 1"))
        .await
        .unwrap();

    let times = server.attempts(3).await;
    let asked = Duration::from_secs(7);
    assert_between(
        times[1] - times[0],
        asked + MIN_DELAY,
        asked + 2 * MIN_DELAY,
    );
    assert_between(
        times[2] - times[1],
        MAX_RETRY_AFTER + 2 * MIN_DELAY,
        MAX_RETRY_AFTER + 4 * MIN_DELAY,
    );
}

#[tokio::test(start_paused = true)]
async fn retries_an_answer_that_says_to_retry() {
    let server = Server::start();
    server.fail([
        Fault::Answer(extension::INITIALIZE, UNAVAILABLE),
        Fault::Answer(extension::SUBSCRIBE, UNAVAILABLE),
        Fault::Answer(extension::INITIALIZE, RESOURCE_EXHAUSTED),
        Fault::Answer(extension::SUBSCRIBE, RESOURCE_EXHAUSTED),
    ]);
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    server.append(1, 1);

    run(&mut app, &mut cursor, server.arrived("ack 1"))
        .await
        .unwrap();

    assert_eq!(app.processed, [1]);
    assert_eq!(server.attempt_count(), 5);
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_request_ends_the_attempt_at_its_limit() {
    let server = Server::start();
    server.fail([Fault::Ignore(extension::INITIALIZE)]);
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    server.append(1, 1);

    run(&mut app, &mut cursor, server.arrived("ack 1"))
        .await
        .unwrap();

    let times = server.attempts(2).await;
    assert_between(
        times[1] - times[0],
        ATTEMPT_LIMIT + MIN_DELAY,
        ATTEMPT_LIMIT + 2 * MIN_DELAY,
    );
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_ping_ends_the_connection_at_its_limit() {
    let server = Server::start();
    server.fail([Fault::Ignore(extension::PING)]);
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    server.append(1, 1);

    run(&mut app, &mut cursor, async {
        server.arrived("ack 1").await;
        let quiet = Instant::now();
        server.arrived("kelson/ping").await;
        // The event reaches the connection that is about to be given up.
        server.append(2, 2);
        let times = server.attempts(2).await;
        assert_between(
            times[1] - quiet,
            PING_INTERVAL + KEEP_ALIVE + MIN_DELAY,
            PING_INTERVAL + KEEP_ALIVE + 2 * MIN_DELAY,
        );
        server.arrived("ack 2").await;
    })
    .await
    .unwrap();

    assert_eq!(app.processed, [1, 2]);
}

#[tokio::test(start_paused = true)]
async fn stops_at_an_error_that_another_connection_would_not_fix() {
    for fault in [
        Fault::Refused("401 Unauthorized\r\n"),
        Fault::Answer(extension::INITIALIZE, -32601),
        Fault::Answer(extension::SUBSCRIBE, -32602),
        Fault::StartElsewhere,
        Fault::NoPosition,
    ] {
        let server = Server::start();
        server.fail([fault]);
        let mut app = TestApp::new(&server);
        let mut cursor = cursor();

        server.append(1, 1);

        let result = run(&mut app, &mut cursor, server.arrived("ack 1")).await;

        let error = client_error(result);
        assert!(!error.is_transient(), "{error:?}");
        assert_eq!(server.attempt_count(), 1, "{error:?}");
        assert!(app.saved.is_empty(), "{error:?}");
        assert!(app.processed.is_empty(), "{error:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_blank_session_id_stops_before_subscribing() {
    let server = Server::start();
    server.fail([Fault::BlankSession]);
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();

    let result = run(&mut app, &mut cursor, server.arrived("subscribe 0")).await;

    assert!(matches!(client_error(result), ConnectionError::Protocol));
    assert_eq!(server.received(), ["initialize"]);
    assert!(app.saved.is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_application_says_whether_to_connect_again() {
    let server = Server::start();
    let mut app = TestApp::new(&server);
    app.connect_errors.extend([
        ConnectError::Retry("the token server is down".into()),
        ConnectError::Stop("the token server refused the password".into()),
    ]);
    let mut cursor = cursor();

    let result = run(&mut app, &mut cursor, pending()).await;

    assert_eq!(
        result.unwrap_err().to_string(),
        "the token server refused the password"
    );
    assert!(app.connect_errors.is_empty());
    assert_eq!(server.attempt_count(), 0);
}

#[tokio::test(start_paused = true)]
async fn another_identity_does_not_use_the_saved_cursor() {
    let server = Server::start();
    let mut app = TestApp::new(&server);
    app.identity = "bob";
    let mut cursor = cursor();
    cursor.session = Some("earlier".into());
    cursor.seq = 7;

    let result = run(&mut app, &mut cursor, pending()).await;

    assert_eq!(result.unwrap_err().to_string(), "the identity changed");
    assert_eq!(server.received(), Vec::<String>::new());
    assert_eq!(server.attempt_count(), 1);
    assert_eq!(cursor.session.as_deref(), Some("earlier"));
    assert_eq!(cursor.seq, 7);
}

#[tokio::test(start_paused = true)]
async fn an_event_that_fails_is_not_acknowledged_or_passed() {
    let server = Server::start();
    let mut app = TestApp::new(&server);
    app.fails_at = Some(2);
    let mut cursor = cursor();
    server.append(1, 3);

    let result = run(&mut app, &mut cursor, pending()).await;

    assert_eq!(result.unwrap_err().to_string(), "cannot apply the event");
    assert_eq!(cursor.seq, 1);
    assert_eq!(app.processed, [1]);
    server.cut().await;
    assert_eq!(server.received(), ["initialize", "subscribe 0", "ack 1"]);
}

#[tokio::test(start_paused = true)]
async fn shutdown_ends_the_wait_for_the_next_attempt() {
    let server = Server::start();
    server.always_fail(Fault::Unreachable);
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    let started = Instant::now();

    run(&mut app, &mut cursor, async {
        server.attempts(1).await;
    })
    .await
    .unwrap();

    assert!(started.elapsed() < MIN_DELAY, "{:?}", started.elapsed());
    assert_eq!(server.attempt_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn shutdown_ends_an_attempt_that_waits_for_the_server() {
    let server = Server::start();
    server.always_fail(Fault::Ignore(extension::INITIALIZE));
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    let started = Instant::now();

    run(&mut app, &mut cursor, server.arrived("initialize"))
        .await
        .unwrap();

    assert!(started.elapsed() < ATTEMPT_LIMIT, "{:?}", started.elapsed());
}

#[tokio::test(start_paused = true)]
async fn shutdown_ends_the_wait_for_a_ping() {
    let server = Server::start();
    server.always_fail(Fault::Ignore(extension::PING));
    let mut app = TestApp::new(&server);
    let mut cursor = cursor();
    let started = Instant::now();

    run(&mut app, &mut cursor, server.arrived("kelson/ping"))
        .await
        .unwrap();

    assert!(
        started.elapsed() < PING_INTERVAL + KEEP_ALIVE,
        "{:?}",
        started.elapsed()
    );
    assert_eq!(server.attempt_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn shutdown_lets_the_event_in_progress_finish() {
    let server = Server::start();
    let mut app = TestApp::new(&server);
    app.processing_takes = Duration::from_secs(10);
    let mut started = app.started.subscribe();
    let mut cursor = cursor();
    server.append(1, 2);

    run(&mut app, &mut cursor, async {
        started.wait_for(|seq| *seq == 1).await.unwrap();
    })
    .await
    .unwrap();

    assert_eq!(app.processed, [1]);
    assert_eq!(cursor.seq, 1);
    server.arrived("ack 1").await;
}

#[tokio::test(start_paused = true)]
async fn shutdown_waits_only_until_the_acknowledgement_deadline() {
    let server = Server::start();
    server.fail([Fault::BlockAck]);
    let mut app = TestApp::new(&server);
    let mut started = app.started.subscribe();
    let mut cursor = cursor();
    server.append(1, 1);
    let start = Instant::now();

    run(&mut app, &mut cursor, async {
        started.wait_for(|seq| *seq == 1).await.unwrap();
    })
    .await
    .unwrap();

    assert_between(start.elapsed(), KEEP_ALIVE, KEEP_ALIVE + TICK);
    assert_eq!(cursor.seq, 1);
    assert_eq!(server.attempt_count(), 1);
    server.cut().await;
}

struct TestApp {
    server: Arc<Server>,
    identity: &'static str,
    // The cursor of each call of `save`.
    saved: Vec<Cursor>,
    // The sequence of each event that was processed to its end.
    processed: Vec<u64>,
    // The sequence of the event that is being processed.
    started: watch::Sender<u64>,
    processing_takes: Duration,
    fails_at: Option<u64>,
    // What the next calls of `connect` return instead of a connection.
    connect_errors: VecDeque<ConnectError>,
}

impl TestApp {
    fn new(server: &Arc<Server>) -> Self {
        Self {
            server: Arc::clone(server),
            identity: "alice",
            saved: Vec::new(),
            processed: Vec::new(),
            started: watch::Sender::default(),
            processing_takes: Duration::ZERO,
            fails_at: None,
            connect_errors: VecDeque::new(),
        }
    }
}

impl App for TestApp {
    async fn connect(&mut self) -> Result<(String, Connection), ConnectError> {
        if let Some(error) = self.connect_errors.pop_front() {
            return Err(error);
        }

        let stream = self.server.open()?;
        let socket = Connector::default()
            .connect_stream(stream, "ws://localhost/")
            .await
            .map_err(ConnectionError::from)?;

        Ok((
            self.identity.to_owned(),
            Connection::from_websocket(socket).unwrap(),
        ))
    }

    async fn save(&mut self, cursor: &Cursor) -> Result<(), Failure> {
        self.saved.push(cursor.clone());

        Ok(())
    }

    async fn process(&mut self, event: Value, cursor: &Cursor) -> Result<(), Failure> {
        assert_eq!(event["sequence"], json!(cursor.seq.to_string()));
        self.started.send_replace(cursor.seq);
        sleep(self.processing_takes).await;
        if self.fails_at == Some(cursor.seq) {
            return Err("cannot apply the event".into());
        }

        self.processed.push(cursor.seq);

        Ok(())
    }
}

fn cursor() -> Cursor {
    Cursor {
        identity: "alice".into(),
        session: None,
        seq: 0,
    }
}

// Runs the loop while `script` plays the server, and shuts it down when `script` is done. A loop
// that ends by itself ends the script too.
async fn run(
    app: &mut TestApp,
    cursor: &mut Cursor,
    script: impl Future<Output = ()>,
) -> Result<(), Failure> {
    let (stop, stopped) = oneshot::channel::<()>();
    let shutdown = async {
        let _ = stopped.await;
    };

    timeout(RUN_LIMIT, async {
        let mut follow = pin!(follow(app, cursor, shutdown));
        tokio::select! {
            result = &mut follow => return result,
            () = script => {},
        }

        stop.send(()).unwrap();

        follow.await
    })
    .await
    .expect("the loop neither returned nor followed the script")
}

fn assert_between(actual: Duration, least: Duration, most: Duration) {
    assert!(
        actual >= least && actual <= most + TICK,
        "{actual:?} is not between {least:?} and {most:?}"
    );
}

fn client_error(result: Result<(), Failure>) -> ConnectionError {
    *result.unwrap_err().downcast::<ConnectionError>().unwrap()
}
