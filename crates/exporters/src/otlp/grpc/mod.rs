//! Requests with gRPC.
//!
//! The exporters of the library take the headers and the compression of the variables of the process also when the program says
//! something else. So these send exactly what the target says.

mod exporters;
mod retry;

use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use http::HeaderMap;
use opentelemetry_sdk::error::{OTelSdkError, OTelSdkResult};
use tokio::runtime::Handle;
use tonic::codec::CompressionEncoding;
use tonic::metadata::MetadataMap;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint, Identity};
use tonic::{Code, Request, Response, Status};

pub(super) use exporters::{Logs, Metrics, Spans};

use super::{Compression, Target, tls};

/// Sends requests to one service.
#[derive(Debug, Clone)]
struct Connection {
    channel: Channel,
    headers: MetadataMap,
    compression: Option<CompressionEncoding>,
    timeout: Duration,
    runtime: Handle,
}

impl Connection {
    /// It connects with the first request.
    fn new(target: &Target, runtime: &Handle) -> Result<Self> {
        if !is_allowed(&target.headers) {
            let text = "gRPC sets the headers `te` and `content-type` itself.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        // The text of the library can hold the address, and an address can hold a key.
        let wrong = |_| {
            let text = "The settings of an exporter for the telemetry are not valid.";
            Error::new(ErrorKind::InvalidValue, text)
        };
        let mut endpoint = Endpoint::from_shared(target.endpoint.clone()).map_err(wrong)?;
        if target.is_encrypted() {
            endpoint = endpoint.tls_config(tls_of(target)?).map_err(wrong)?;
        }
        let _inside = runtime.enter();
        Ok(Self {
            channel: endpoint.connect_lazy(),
            headers: MetadataMap::from_headers(target.headers.clone()),
            compression: match target.compression {
                Compression::None => None,
                Compression::Gzip => Some(CompressionEncoding::Gzip),
                Compression::Deflate => Some(CompressionEncoding::Deflate),
            },
            timeout: target.timeout,
            runtime: runtime.clone(),
        })
    }

    fn request<T>(&self, body: T) -> Request<T> {
        let mut request = Request::new(body);
        *request.metadata_mut() = self.headers.clone();
        request
    }

    /// Sends one request, and sends it again after a failure that can pass. All of it has one time limit.
    ///
    /// The library works on a thread of its own, and the request runs on the runtime of the program.
    async fn send<T, F>(&self, once: impl Fn(Self) -> F + Send + 'static) -> OTelSdkResult
    where
        T: Send + 'static,
        F: Future<Output = std::result::Result<Response<T>, Status>> + Send + 'static,
    {
        let timeout = self.timeout;
        let connection = self.clone();
        // The clock of the time limit belongs to the runtime, so the limit starts there.
        let work = async move {
            let work = retry::until_done(move || once(connection.clone()));
            tokio::time::timeout(timeout, work).await
        };
        match self.runtime.spawn(work).await {
            Ok(Ok(Ok(_))) => Ok(()),
            Ok(Ok(Err(status))) => Err(failed(&status)),
            Ok(Err(_)) => Err(OTelSdkError::Timeout(timeout)),
            Err(_) => {
                let text = "The runtime ended before the telemetry was out.";
                Err(OTelSdkError::InternalFailure(text.to_owned()))
            }
        }
    }
}

/// The text of a service can repeat a header, so only its code is in the error. A failure of the connection has its reason.
fn failed(status: &Status) -> OTelSdkError {
    let mut text = format!(
        "The service for the telemetry answered with {:?}.",
        status.code()
    );
    if status.code() == Code::Unavailable
        && let Some(error) = std::error::Error::source(status)
    {
        text = format!("There is no connection to the service for the telemetry: {error}.");
    }
    OTelSdkError::InternalFailure(text)
}

fn tls_of(target: &Target) -> Result<ClientTlsConfig> {
    let config = ClientTlsConfig::new();
    let config = match &target.tls.trusted {
        Some(text) => {
            tls::check(text, "trusted certificate")?;
            config.ca_certificate(Certificate::from_pem(text))
        }
        // Without this the library trusts no certificate at all.
        None => config.with_enabled_roots(),
    };
    Ok(match &target.tls.identity {
        Some(own) => {
            tls::check(&own.certificate, "own certificate")?;
            tls::check(&own.key, "key of the own certificate")?;
            config.identity(Identity::from_pem(&own.certificate, &own.key))
        }
        None => config,
    })
}

/// The headers cannot be sent when gRPC uses one of them itself.
fn is_allowed(headers: &HeaderMap) -> bool {
    !headers.contains_key("te") && !headers.contains_key(http::header::CONTENT_TYPE)
}
