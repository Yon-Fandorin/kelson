//! A gRPC collector that fails, stalls or delays as each case needs.

use std::{
    fs, mem,
    net::{SocketAddr, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use kelson_http::axum::body::Body;
use opentelemetry_proto::tonic::{
    collector::{
        logs::v1::{
            ExportLogsPartialSuccess, ExportLogsServiceRequest, ExportLogsServiceResponse,
            logs_service_server::{LogsService, LogsServiceServer},
        },
        metrics::v1::{
            ExportMetricsServiceRequest, ExportMetricsServiceResponse,
            metrics_service_server::{MetricsService, MetricsServiceServer},
        },
        trace::v1::{
            ExportTraceServiceRequest, ExportTraceServiceResponse,
            trace_service_server::{TraceService, TraceServiceServer},
        },
    },
    common::v1::any_value::Value,
    logs::v1::LogRecord,
    resource::v1::Resource,
};
use tempfile::TempDir;
use tokio::{net::TcpSocket, runtime::Builder, time};
use tonic::{
    Request, Response, Status, async_trait,
    body::Body as GrpcBody,
    codegen::{
        http,
        tokio_stream::{self, StreamExt},
    },
    metadata::MetadataMap,
    transport::{Server, server::TcpIncoming},
};
use tower::util::MapResponseLayer;

use crate::{command::probe_command, support};

// Larger than the 4 MiB that the client accepts in a response.
const OVERSIZED_MESSAGE: usize = 5 * 1024 * 1024;

#[derive(Default)]
pub struct Received {
    pub logs: Vec<LogRecord>,
    pub spans: Vec<String>,
    pub metrics: Vec<String>,
    // Signal and metadata of each export request.
    pub requests: Vec<(&'static str, MetadataMap)>,
    log_requests: usize,
    pub stderr: String,
}

#[derive(Clone)]
struct Collector {
    case: &'static str,
    address: SocketAddr,
    directory: PathBuf,
    received: Arc<Mutex<Received>>,
}

impl Collector {
    fn accept(&self, signal: &'static str, metadata: &MetadataMap, resources: &[Option<Resource>]) {
        for resource in resources {
            assert_service(resource.as_ref().unwrap());
        }

        let mut received = self.received.lock().unwrap();
        received.requests.push((signal, metadata.clone()));
    }

    async fn wait_before_accepting(&self) {
        match self.case {
            // Linux sends the SYN that the full queue dropped again after a second.
            "grpc-slow-connect" => {
                while !waits_for_syn_ack(self.address) {
                    time::sleep(Duration::from_millis(10)).await;
                }
            },
            "grpc-reconnect" => {
                let stderr = self.directory.join("stderr");
                while !fs::read_to_string(&stderr)
                    .is_ok_and(|text| text.contains("OTLP gRPC export failed"))
                {
                    time::sleep(Duration::from_millis(10)).await;
                }

                self.mark("listening");
            },
            _ => {},
        }
    }

    fn mark(&self, file: &str) {
        fs::write(self.directory.join(file), []).unwrap();
    }
}

#[async_trait]
impl TraceService for Collector {
    async fn export(
        &self,
        request: Request<ExportTraceServiceRequest>,
    ) -> Result<Response<ExportTraceServiceResponse>, Status> {
        let (metadata, _, body) = request.into_parts();
        let resources: Vec<_> = body
            .resource_spans
            .iter()
            .map(|r| r.resource.clone())
            .collect();
        self.accept("traces", &metadata, &resources);
        let spans = body
            .resource_spans
            .into_iter()
            .flat_map(|resource| resource.scope_spans)
            .flat_map(|scope| scope.spans)
            .map(|span| span.name);
        self.received.lock().unwrap().spans.extend(spans);

        Ok(Response::new(ExportTraceServiceResponse::default()))
    }
}

#[async_trait]
impl MetricsService for Collector {
    async fn export(
        &self,
        request: Request<ExportMetricsServiceRequest>,
    ) -> Result<Response<ExportMetricsServiceResponse>, Status> {
        let (metadata, _, body) = request.into_parts();
        let resources: Vec<_> = body
            .resource_metrics
            .iter()
            .map(|r| r.resource.clone())
            .collect();
        self.accept("metrics", &metadata, &resources);
        let metrics = body
            .resource_metrics
            .into_iter()
            .flat_map(|resource| resource.scope_metrics)
            .flat_map(|scope| scope.metrics)
            .map(|metric| metric.name);
        self.received.lock().unwrap().metrics.extend(metrics);

        Ok(Response::new(ExportMetricsServiceResponse::default()))
    }
}

#[async_trait]
impl LogsService for Collector {
    async fn export(
        &self,
        request: Request<ExportLogsServiceRequest>,
    ) -> Result<Response<ExportLogsServiceResponse>, Status> {
        let (metadata, _, body) = request.into_parts();
        let resources: Vec<_> = body
            .resource_logs
            .iter()
            .map(|r| r.resource.clone())
            .collect();
        self.accept("logs", &metadata, &resources);
        let logs: Vec<_> = body
            .resource_logs
            .into_iter()
            .flat_map(|resource| resource.scope_logs)
            .flat_map(|scope| scope.log_records)
            .collect();
        // The client retries some statuses, so answer every attempt of this batch alike.
        let first_batch = logs.iter().any(|log| text(log) == "first batch");
        let count = {
            let mut received = self.received.lock().unwrap();
            received.logs.extend(logs);
            received.log_requests += 1;

            received.log_requests
        };

        let response = ExportLogsServiceResponse::default();

        match (self.case, count) {
            ("grpc-slow-connect", _) => {
                // With the second that connecting took, this passes the three-second limit.
                time::sleep(Duration::from_millis(2200)).await;

                Ok(Response::new(response))
            },
            // Each attempt fits in three seconds, but the two together do not.
            ("grpc-retry", _) => {
                time::sleep(Duration::from_secs(2)).await;
                if count == 1 {
                    return Err(Status::unavailable("retry"));
                }

                Ok(Response::new(response))
            },
            // The server message could repeat a credential, so it must not be logged.
            ("grpc-recovery", 1 | 2) => {
                let file = if count == 1 {
                    "rejected"
                } else {
                    "rejected-again"
                };

                self.mark(file);

                Err(Status::unauthenticated("secret-marker"))
            },
            ("grpc-slow", 1) => {
                self.mark("rejected");
                time::sleep(Duration::from_secs(8)).await;

                Ok(Response::new(response))
            },
            ("grpc-stalled", _) if first_batch => {
                self.mark("rejected");
                let mut response = Response::new(response);
                response.extensions_mut().insert(Stall);

                Ok(response)
            },
            ("grpc-oversized", _) if first_batch => {
                self.mark("rejected");

                Ok(Response::new(ExportLogsServiceResponse {
                    partial_success: Some(ExportLogsPartialSuccess {
                        rejected_log_records: 0,
                        error_message: "x".repeat(OVERSIZED_MESSAGE),
                    }),
                }))
            },
            ("grpc-recovery" | "grpc-slow" | "grpc-oversized" | "grpc-stalled", _) => {
                self.mark("accepted");

                Ok(Response::new(response))
            },
            _ => Ok(Response::new(response)),
        }
    }
}

#[derive(Clone)]
struct Stall;

// Leave the stream open without trailers while the server keeps answering HTTP/2 pings.
fn stall_response(mut response: http::Response<GrpcBody>) -> http::Response<GrpcBody> {
    if response.extensions_mut().remove::<Stall>().is_none() {
        return response;
    }

    response.map(|body| {
        let data = Body::new(body)
            .into_data_stream()
            .take(1)
            .chain(tokio_stream::pending());

        GrpcBody::new(Body::from_stream(data))
    })
}

fn assert_service(resource: &Resource) {
    let attributes: Vec<_> = resource
        .attributes
        .iter()
        .map(|a| {
            (
                a.key.as_str(),
                a.value.as_ref().and_then(|v| v.value.as_ref()),
            )
        })
        .collect();
    assert_eq!(
        attributes,
        [("service.name", Some(&Value::StringValue("shop".to_owned())))]
    );
}

pub fn capture(case: &'static str) -> Received {
    let dir = TempDir::new().unwrap();
    let runtime = Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let incoming = {
        let _context = runtime.enter();

        match case {
            "grpc-slow-connect" | "grpc-reconnect" => full_backlog(),
            _ => TcpIncoming::bind("127.0.0.1:0".parse().unwrap()).unwrap(),
        }
    };

    let address = incoming.local_addr().unwrap();
    let collector = Collector {
        case,
        address,
        directory: dir.path().to_owned(),
        received: Arc::default(),
    };

    let origin = format!("http://{address}");
    fs::write(dir.path().join("origin"), origin).unwrap();
    let server = Server::builder()
        .layer(MapResponseLayer::new(stall_response))
        .add_service(TraceServiceServer::new(collector.clone()))
        .add_service(MetricsServiceServer::new(collector.clone()))
        .add_service(LogsServiceServer::new(collector.clone()))
        .serve_with_incoming(incoming);
    let receiver = collector.clone();
    runtime.spawn(async move {
        receiver.wait_before_accepting().await;

        server.await
    });

    let stderr = support::run(&mut probe_command(case), dir.path(), case, || false);
    runtime.shutdown_background();

    let mut received = mem::take(&mut *collector.received.lock().unwrap());
    received.stderr = stderr;

    received
}

// Linux queues one connection even with a zero backlog, then drops SYNs until accept.
fn full_backlog() -> TcpIncoming {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(0).unwrap();
    drop(TcpStream::connect(listener.local_addr().unwrap()).unwrap());

    TcpIncoming::from(listener)
}

// Returns whether a client has sent a SYN to `address` that nothing has answered.
fn waits_for_syn_ack(address: SocketAddr) -> bool {
    let SocketAddr::V4(address) = address else {
        panic!("the full backlog requires an IPv4 listener");
    };

    // Linux prints the IPv4 address in native byte order and the port as a number.
    let ip = u32::from_ne_bytes(address.ip().octets());
    let peer = format!("{ip:08X}:{:04X}", address.port());

    // The fourth column is the state, SYN_SENT here. The sixth starts with 01 once the timer
    // that sends the SYN again is set.
    fs::read_to_string("/proc/net/tcp").is_ok_and(|table| {
        table.lines().any(|line| {
            let columns: Vec<_> = line.split_whitespace().collect();

            matches!(columns[..], [_, _, remote, "02", _, timer, ..]
                if remote == peer && timer.starts_with("01"))
        })
    })
}

pub fn bodies(received: &Received) -> Vec<&str> {
    received.logs.iter().map(text).collect()
}

fn text(log: &LogRecord) -> &str {
    match log.body.as_ref().and_then(|body| body.value.as_ref()) {
        Some(Value::StringValue(text)) => text,
        other => panic!("expected a text body, got {other:?}"),
    }
}
