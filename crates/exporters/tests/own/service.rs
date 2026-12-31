//! A service for spans with gRPC, for the tests.

use std::sync::{Arc, Mutex};

use opentelemetry_proto::tonic::collector::trace::v1::trace_service_server::{
    TraceService, TraceServiceServer,
};
use opentelemetry_proto::tonic::collector::trace::v1::{
    ExportTraceServiceRequest, ExportTraceServiceResponse,
};
use tokio::net::TcpListener;
use tonic::codec::CompressionEncoding;
use tonic::metadata::MetadataMap;
use tonic::transport::ServerTlsConfig;
use tonic::transport::server::TcpIncoming;
use tonic::{Request, Response, Status};

/// Keeps what it gets, and fails first with the given answers.
#[derive(Clone, Default)]
pub struct Service(Arc<Mutex<Notes>>);

#[derive(Default)]
struct Notes {
    seen: Vec<(MetadataMap, ExportTraceServiceRequest)>,
    failures: Vec<Status>,
}

impl Service {
    /// The answers for the first requests, the last one first.
    pub fn failing(failures: impl IntoIterator<Item = Status>) -> Self {
        let service = Self::default();
        service.0.lock().unwrap().failures.extend(failures);
        service
    }

    pub fn seen(&self) -> Vec<(MetadataMap, ExportTraceServiceRequest)> {
        self.0.lock().unwrap().seen.clone()
    }

    /// Runs until the test ends. It takes only bodies in this form. Gives the port.
    pub async fn run(
        &self,
        form: Option<CompressionEncoding>,
        tls: Option<ServerTlsConfig>,
    ) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut server = TraceServiceServer::new(self.clone());
        if let Some(form) = form {
            server = server.accept_compressed(form);
        }
        let mut builder = tonic::transport::Server::builder();
        if let Some(tls) = tls {
            builder = builder.tls_config(tls).unwrap();
        }
        let work = builder.add_service(server);
        tokio::spawn(work.serve_with_incoming(TcpIncoming::from(listener)));
        port
    }
}

#[tonic::async_trait]
impl TraceService for Service {
    async fn export(
        &self,
        request: Request<ExportTraceServiceRequest>,
    ) -> Result<Response<ExportTraceServiceResponse>, Status> {
        let mut notes = self.0.lock().unwrap();
        let seen = (request.metadata().clone(), request.into_inner());
        notes.seen.push(seen);
        notes.failures.pop().map_or_else(
            || Ok(Response::new(ExportTraceServiceResponse::default())),
            Err,
        )
    }
}
