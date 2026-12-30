//! Checks OTLP exports and the providers installed by the app.

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

use kelson::{
    App, RunError, telemetry,
    telemetry::opentelemetry::{
        InstrumentationScope, global,
        metrics::{Meter, MeterProvider, NoopMeterProvider},
        trace::Tracer,
    },
};

use crate::probe::{LIMIT, Probe};

#[test]
fn telemetry_headers_from_settings_reach_the_collector() {
    let mut probe = Probe::start("otlp-headers");
    probe.finish(0);

    let log = probe.stderr();
    assert!(!log.contains("secret-marker"), "{log}");
}

#[test]
fn what_libraries_record_through_the_opentelemetry_globals_reaches_the_collector() {
    Probe::start("otlp-globals").finish(0);
}

#[test]
fn an_app_without_a_collector_keeps_its_own_global_providers() {
    Probe::start("own-globals").finish(0);
}

#[cfg(feature = "otlp-grpc")]
#[test]
fn telemetry_protocol_from_settings_selects_grpc() {
    Probe::start("otlp-grpc").finish(0);
}

// Expects the shutdown to report a metric that the collector did not take.
pub async fn check_failed_export() {
    let result = App::new("shop")
        .run_with(|cx| async move {
            let meter = cx.meter("shop").ok_or("missing meter")?;
            meter.u64_counter("orders").build().add(1, &[]);

            Ok(())
        })
        .await;
    assert!(
        matches!(
            result,
            Err(RunError::Flush(telemetry::Error::OtlpShutdown {
                signal: "metrics"
            }))
        ),
        "{result:?}"
    );
}

// Expects the collector address path and the headers of `kelson.toml` on the export requests.
pub async fn check_otlp_headers() {
    let (address, requests) = http_collector();
    fs::write(
        "kelson.toml",
        format!(
            r#"
[telemetry]
otlp = "http://{address}/ingest"

[telemetry.otlp_headers]
authorization = "${{OTLP_AUTH}}"
x-tenant = "file:shop"
"#
        ),
    )
    .unwrap();

    App::new("shop")
        .configure(|config| config.environment([("OTLP_AUTH", "Bearer secret-marker")]))
        .run_with(|cx| async move {
            let meter = cx.meter("shop").ok_or("missing meter")?;
            meter.u64_counter("orders").build().add(1, &[]);

            Ok(())
        })
        .await
        .unwrap();

    // The collector answers before it hands over the request, so the run can return first.
    let (request, _) = requests.recv_timeout(LIMIT).unwrap();
    assert_eq!(request[0], "POST /ingest/v1/metrics HTTP/1.1");
    for header in ["authorization: Bearer secret-marker", "x-tenant: file:shop"] {
        assert!(request.iter().any(|line| line == header), "{request:?}");
    }
}

// Expects a span and a metric recorded through OpenTelemetry's globals on the export requests,
// and a trace header from the global propagator.
pub async fn check_otlp_globals() {
    let (address, requests) = http_collector();
    fs::write(
        "kelson.toml",
        format!("telemetry.otlp = \"http://{address}\""),
    )
    .unwrap();

    // With a collector configured, startup replaces this meter provider.
    let own = OwnMeters::default();
    global::set_meter_provider(own.clone());

    App::new("shop")
        .run_with(|_| async {
            let mut headers = HashMap::new();
            global::tracer("library").in_span("library.query", |_| {
                global::get_text_map_propagator(|propagator| propagator.inject(&mut headers));
            });
            assert!(headers.contains_key("traceparent"), "{headers:?}");
            let calls = global::meter("library")
                .u64_counter("library.calls")
                .build();
            calls.add(1, &[]);

            Ok(())
        })
        .await
        .unwrap();

    assert_eq!(own.0.load(Ordering::Relaxed), 0);
    // Each signal has a request of its own, in either order.
    let mut missing = vec!["library.query", "library.calls"];
    while !missing.is_empty() {
        let (_, body) = requests.recv_timeout(LIMIT).unwrap();
        missing.retain(|name| !body.windows(name.len()).any(|part| part == name.as_bytes()));
    }
}

// Expects an app without a collector to keep the global provider that was there before it.
pub async fn check_own_globals() {
    let own = OwnMeters::default();
    global::set_meter_provider(own.clone());

    App::new("shop")
        .run_with(|_| async {
            global::meter("library");

            Ok(())
        })
        .await
        .unwrap();

    assert_eq!(own.0.load(Ordering::Relaxed), 1);
}

// Expects the export that `kelson.toml` asks for over gRPC to open an HTTP/2 connection.
#[cfg(feature = "otlp-grpc")]
pub async fn check_otlp_grpc() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (sender, prefaces) = mpsc::channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut preface = [0; 14];
            stream.unwrap().read_exact(&mut preface).unwrap();
            sender.send(preface).unwrap();
        }
    });
    fs::write(
        "kelson.toml",
        format!(
            r#"
[telemetry]
otlp = "http://{address}"
otlp_protocol = "grpc"
"#
        ),
    )
    .unwrap();

    // The listener closes each connection, so the final export fails.
    let result = App::new("shop")
        .run_with(|cx| async move {
            let meter = cx.meter("shop").ok_or("missing meter")?;
            meter.u64_counter("orders").build().add(1, &[]);

            Ok(())
        })
        .await;

    assert!(matches!(result, Err(RunError::Flush(_))), "{result:?}");
    // The listener closes a connection before it hands over the bytes, so the run can return
    // first.
    assert_eq!(&prefaces.recv_timeout(LIMIT).unwrap(), b"PRI * HTTP/2.0");
}

// Count the meters that use the application's own provider.
#[derive(Clone, Default)]
struct OwnMeters(Arc<AtomicUsize>);

impl MeterProvider for OwnMeters {
    fn meter_with_scope(&self, scope: InstrumentationScope) -> Meter {
        self.0.fetch_add(1, Ordering::Relaxed);

        NoopMeterProvider::new().meter_with_scope(scope)
    }
}

type Requests = mpsc::Receiver<(Vec<String>, Vec<u8>)>;

fn http_collector() -> (SocketAddr, Requests) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (sender, requests) = mpsc::channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            sender.send(accept_export(stream.unwrap())).unwrap();
        }
    });

    (address, requests)
}

// Accepts one export request and returns its request line with its headers, and its body.
fn accept_export(stream: TcpStream) -> (Vec<String>, Vec<u8>) {
    let mut input = BufReader::new(stream);
    let head: Vec<String> = input
        .by_ref()
        .lines()
        .map(Result::unwrap)
        .take_while(|line| !line.is_empty())
        .collect();
    let length = head
        .iter()
        .find_map(|line| line.strip_prefix("content-length: "))
        .unwrap()
        .parse()
        .unwrap();
    let mut body = vec![0; length];
    input.read_exact(&mut body).unwrap();
    input
        .get_mut()
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .unwrap();

    (head, body)
}
