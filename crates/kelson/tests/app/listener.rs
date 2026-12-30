//! The listener address and routes that an app serves with `App::http`.

use std::{fs, io, net::TcpListener, time::Duration};

use kelson::{
    App, RunError, StartupError,
    http::{
        Http, RequestTimeout,
        axum::{
            Extension, Router,
            body::Bytes,
            extract::DefaultBodyLimit,
            routing::{get, post},
        },
    },
    telemetry,
};
use tokio::{task, time};

use crate::probe::{LIMIT, Probe};

#[test]
fn http_app_serves_its_routes_until_shutdown() {
    Probe::start_with("http-serve", |command| {
        // The server picks a free port and logs it.
        command.env("KELSON__LISTEN__HTTP", "127.0.0.1:0");
    })
    .finish(0);
}

#[test]
fn http_checks_the_listener_before_serving() {
    Probe::start_with("http-config", |command| {
        command.env("KELSON__LISTEN__HTTP", "invalid");
    })
    .finish(0);

    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    Probe::start_with("http-bind", |command| {
        command.env(
            "KELSON__LISTEN__HTTP",
            busy.local_addr().unwrap().to_string(),
        );
    })
    .finish(0);
}

// Runs an HTTP app whose listener setting is invalid or whose address is
// taken.
pub async fn check_listener(case: &str) {
    let app = App::new("shop").http(Router::new());
    let result = time::timeout(LIMIT, app.run()).await.unwrap();
    if case == "http-config" {
        let Err(RunError::Startup(StartupError::Config(error))) = result else {
            panic!("expected a configuration error: {result:?}");
        };

        assert_eq!(error.key, "listen.http");
        telemetry::init(telemetry::Config::default()).unwrap();
    } else {
        let Err(RunError::Task(error)) = result else {
            panic!("expected a listener error: {result:?}");
        };

        assert_eq!(
            error.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::AddrInUse
        );
    }
}

// Requests routes of the served router, then expects shutdown to stop the server.
pub async fn serve_routes() {
    let app = App::new("shop");
    let stop = app.shutdown_handle();
    let limits = (
        DefaultBodyLimit::max(4 * 1024 * 1024),
        RequestTimeout::new(Duration::from_secs(60)),
    );
    let import = post(|file: Bytes| async move { file.len().to_string() }).layer(limits);
    let routes = Router::new()
        .route(
            "/orders",
            get(|Extension(count): Extension<u32>| async move { format!("{count} orders") }),
        )
        .route("/import", import);
    let run = app.http(Http::new(routes).layer(Extension(42_u32))).run();
    tokio::pin!(run);
    let (orders, imported) = tokio::select! {
        result = &mut run => panic!("returned before serving the requests: {result:?}"),
        responses = async {
            let orders = exchange("GET /orders", Vec::new()).await;
            // The body is longer than the default limit.
            let imported = exchange("POST /import", vec![b'x'; 3 * 1024 * 1024]).await;

            (orders, imported)
        } => responses,
    };

    assert!(orders.starts_with("HTTP/1.1 200"), "{orders}");
    assert!(orders.ends_with("42 orders"), "{orders}");
    assert!(imported.starts_with("HTTP/1.1 200"), "{imported}");
    assert!(imported.ends_with("3145728"), "{imported}");
    stop.request_shutdown();
    run.await.unwrap();
}

// Sends a request to the address that the server logs once it listens.
async fn exchange(target: &'static str, body: Vec<u8>) -> String {
    use std::{
        io::{Read, Write},
        net::TcpStream,
    };

    // The line reaches the file through the writer thread.
    let address = loop {
        let log = fs::read_to_string("stderr").unwrap();
        let listening = log
            .split_inclusive('\n')
            .filter(|line| line.ends_with('\n'))
            .find_map(|line| line.split_once("HTTP listening, address: "));
        if let Some((_, address)) = listening {
            break address.trim().to_owned();
        }

        // Waiting here blocks no thread, so a failure elsewhere can end the process.
        time::sleep(Duration::from_millis(5)).await;
    };

    // The server runs on this thread, so the blocking client needs another one.
    task::spawn_blocking(move || {
        let mut stream = TcpStream::connect(address).unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        let head = format!(
            "{target} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(&body).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();

        response
    })
    .await
    .unwrap()
}
