//! Requests with gRPC.

use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_exporters::{Compression, Setup};
use opentelemetry_proto::tonic::collector::trace::v1::trace_service_server::{
    TraceService, TraceServiceServer,
};
use opentelemetry_proto::tonic::collector::trace::v1::{
    ExportTraceServiceRequest, ExportTraceServiceResponse,
};
use tokio::net::TcpListener;
use tonic::codec::CompressionEncoding;
use tonic::{Request, Response, Status};

use super::{start, work};

#[derive(Clone, Default)]
struct Service(Arc<Mutex<Vec<(tonic::metadata::MetadataMap, ExportTraceServiceRequest)>>>);

#[tonic::async_trait]
impl TraceService for Service {
    async fn export(
        &self,
        request: Request<ExportTraceServiceRequest>,
    ) -> Result<Response<ExportTraceServiceResponse>, Status> {
        let seen = (request.metadata().clone(), request.into_inner());
        self.0.lock().unwrap().push(seen);
        Ok(Response::new(ExportTraceServiceResponse::default()))
    }
}

/// The library adds the headers of the process, so the test runs in a process that has a key for another service.
#[tokio::test]
async fn only_the_headers_of_the_program_go_out() {
    let child = "AF_TEST_CHILD";
    if std::env::var_os(child).is_none() {
        let done = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "grpc::only_the_headers_of_the_program_go_out"])
            .env(child, "1")
            .env(
                "OTEL_EXPORTER_OTLP_HEADERS",
                "authorization=env-secret,x-env=1",
            )
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&done.stdout);
        assert!(done.status.success() && text.contains("1 passed"), "{text}");
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let service = Service::default();
    let server = TraceServiceServer::new(service.clone());
    let server = server.accept_compressed(CompressionEncoding::Gzip);
    let server = tonic::transport::Server::builder().add_service(server);
    let server = tokio::spawn(server.serve(address));
    tokio::time::sleep(Duration::from_millis(200)).await;

    let exporters = start(
        Setup::new()
            .service_name("desk")
            .otlp_endpoint(format!("http://{address}"))
            .otlp_headers([("x-api-key", "mine")])
            .otlp_compression(Compression::Gzip),
    );
    work(&exporters);
    let traces = exporters.clone();
    let limit = Duration::from_secs(20);
    // The measurements and the logs have no service here, so only the spans count.
    let _ = tokio::time::timeout(limit, traces.flush()).await.unwrap();
    server.abort();
    let seen = service.0.lock().unwrap();
    let (headers, body) = &seen[0];
    assert_eq!(headers.get("x-api-key").unwrap(), "mine");
    assert!(headers.get("authorization").is_none());
    assert!(headers.get("x-env").is_none());
    let resource = body.resource_spans[0].resource.as_ref().unwrap();
    assert!(
        resource
            .attributes
            .iter()
            .any(|one| one.key == "service.name")
    );
    assert_eq!(body.resource_spans[0].scope_spans[0].spans[0].name, "work");
}
