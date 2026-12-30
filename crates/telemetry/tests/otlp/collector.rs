use std::{
    fs,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    thread,
    time::Duration,
};

use opentelemetry_proto::tonic::{
    collector::{
        logs::v1::ExportLogsServiceRequest, metrics::v1::ExportMetricsServiceRequest,
        trace::v1::ExportTraceServiceRequest,
    },
    common::v1::any_value::Value,
    logs::v1::LogRecord,
    metrics::v1::Metric,
    resource::v1::Resource,
    trace::v1::Span,
};
use prost::Message;
use tempfile::TempDir;

use super::{command::probe_command, support};

pub const ERRORS: &str = "kelson.errors";

#[derive(Default)]
pub struct Capture {
    pub logs: Vec<LogRecord>,
    pub spans: Vec<Span>,
    pub metrics: Vec<Metric>,
    pub requests: Vec<Request>,
    pub stderr: String,
}

// Keep the request line and headers of each export for the protocol checks.
#[derive(Debug)]
pub struct Request {
    pub line: String,
    pub headers: Vec<String>,
}

pub fn capture(case: &str) -> Capture {
    let dir = TempDir::new().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("http://{}/", listener.local_addr().unwrap());
    let origin = match case {
        // The URL parser accepts these dots. The HTTP exporter needs the ASCII origin.
        "sampled" => origin.replace('.', "。"),
        "headers" => format!("{origin}ingest/otlp/"),
        _ => origin,
    };

    fs::write(dir.path().join("origin"), origin).unwrap();
    let mut command = probe_command(case);

    let mut data = Capture::default();
    data.stderr = support::run(&mut command, dir.path(), case, || {
        // The probe can exit partway through the next periodic request.
        if case == "drop" && data.received_both_counters() {
            return false;
        }

        match listener.accept() {
            Ok((stream, _)) => {
                data.receive(stream, case, dir.path());

                true
            },
            Err(e) if e.kind() == ErrorKind::WouldBlock => false,
            Err(e) => panic!("accept failed: {e}"),
        }
    });

    data
}

impl Capture {
    // A periodic export can fall between the two updates after the last handle drops.
    fn received_both_counters(&self) -> bool {
        ["orders", ERRORS]
            .iter()
            .all(|name| self.metrics.iter().any(|metric| metric.name == *name))
    }

    fn receive(&mut self, stream: TcpStream, case: &str, directory: &Path) {
        // Each socket read can wait up to four seconds, longer than the exporter's three-second
        // export timeout.
        const REQUEST_READ_TIMEOUT: Duration = Duration::from_secs(4);

        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(REQUEST_READ_TIMEOUT)).unwrap();
        let mut input = BufReader::new(stream);
        let (received, body) = read_request(&mut input);
        // The `headers` probe is given a collector address with a path.
        let line = match case {
            "headers" => received.line.replacen(" /ingest/otlp/", " /", 1),
            _ => received.line.clone(),
        };

        self.requests.push(received);
        self.decode(&line, &body);

        if case == "truncated-refusal" {
            // The collector closes the connection without sending the promised body.
            write!(
                input.get_mut(),
                "HTTP/1.1 401 Unauthorized\r\nContent-Length: 1\r\nConnection: close\r\n\r\n"
            )
            .unwrap();

            return;
        }

        if case == "slow" && self.logs.len() == 1 {
            let stream = input.get_mut();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            // The server tries to send one byte every 800 ms, so waiting for all six takes at least
            // 4.8 seconds, longer than the three-second export timeout for the whole response.
            for _ in 0..6 {
                thread::sleep(Duration::from_millis(800));
                if stream.write_all(&[0]).is_err() {
                    break;
                }
            }

            fs::write(directory.join("rejected"), []).unwrap();

            return;
        }

        let reject = case == "recovery" && matches!(self.logs.len(), 1 | 2);
        let status = if reject {
            "307 Temporary Redirect\r\nLocation: /unexpected"
        } else {
            "200 OK"
        };

        write!(input.get_mut(), "HTTP/1.1 {status}\r\nContent-Type: application/x-protobuf\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        if case == "drop" && self.received_both_counters() {
            fs::write(directory.join("recorded"), []).unwrap();
        }

        if matches!(case, "recovery" | "slow") {
            let name = match reject {
                true if self.logs.len() == 2 => "rejected-again",
                true => "rejected",
                false => "accepted",
            };

            fs::write(directory.join(name), []).unwrap();
        }
    }

    fn decode(&mut self, request: &str, body: &[u8]) {
        match request {
            "POST /v1/logs HTTP/1.1" => {
                for logs in ExportLogsServiceRequest::decode(body)
                    .unwrap()
                    .resource_logs
                {
                    assert_resource(logs.resource.unwrap());
                    self.logs
                        .extend(logs.scope_logs.into_iter().flat_map(|s| s.log_records));
                }
            },
            "POST /v1/traces HTTP/1.1" => {
                for spans in ExportTraceServiceRequest::decode(body)
                    .unwrap()
                    .resource_spans
                {
                    assert_resource(spans.resource.unwrap());
                    self.spans
                        .extend(spans.scope_spans.into_iter().flat_map(|s| s.spans));
                }
            },
            "POST /v1/metrics HTTP/1.1" => {
                for metrics in ExportMetricsServiceRequest::decode(body)
                    .unwrap()
                    .resource_metrics
                {
                    assert_resource(metrics.resource.unwrap());
                    for scope in metrics.scope_metrics {
                        if scope.metrics.iter().any(|m| m.name == ERRORS) {
                            assert_eq!(scope.scope.as_ref().unwrap().name, "kelson-telemetry");
                        }

                        self.metrics.extend(scope.metrics);
                    }
                }
            },
            other => panic!("unexpected request {other}"),
        }
    }
}

// Reads one protobuf request and returns it with its body.
fn read_request(input: &mut BufReader<TcpStream>) -> (Request, Vec<u8>) {
    let mut line = String::new();
    input.read_line(&mut line).unwrap();
    let mut headers = Vec::new();
    let mut length = None;
    let mut protobuf = false;
    for header in input.by_ref().lines() {
        let header = header.unwrap();
        if header.is_empty() {
            break;
        }

        let lowercase = header.to_ascii_lowercase();
        if let Some(n) = lowercase.strip_prefix("content-length:") {
            length = Some(n.trim().parse::<usize>().unwrap());
        }

        protobuf |= lowercase == "content-type: application/x-protobuf";
        headers.push(header);
    }

    assert!(protobuf);

    let mut body = vec![0; length.unwrap()];
    input.read_exact(&mut body).unwrap();
    let line = line.trim().to_owned();

    (Request { line, headers }, body)
}

fn assert_resource(resource: Resource) {
    assert_eq!(resource.attributes.len(), 1);
    let name = &resource.attributes[0];
    assert_eq!(name.key, "service.name");
    assert_eq!(
        name.value.as_ref().unwrap().value,
        Some(Value::StringValue("shop".into()))
    );
}
