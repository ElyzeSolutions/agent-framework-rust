//! Requests with HTTP.

use agent_framework_core::types::{Error, ErrorKind, Result};
use async_trait::async_trait;
use http::header::{CONTENT_ENCODING, CONTENT_TYPE, USER_AGENT};
use http::{HeaderMap, Request, Response};
use opentelemetry_http::{Bytes, HttpClient, HttpError};
use opentelemetry_otlp::{Compression as Wire, WithExportConfig, WithHttpConfig};
use tokio::runtime::Handle;

use super::{Compression, Target};

pub(super) fn configure<B: WithExportConfig + WithHttpConfig>(
    builder: B,
    target: &Target,
    runtime: &Handle,
) -> Result<B> {
    let builder = builder
        .with_endpoint(target.endpoint.clone())
        .with_timeout(target.timeout)
        .with_http_client(Sender::new(target, runtime)?);
    Ok(match target.compression {
        Compression::Gzip => builder.with_compression(Wire::Gzip),
        Compression::None => builder,
    })
}

/// Sends the bodies. The library works on a thread of its own, and the request runs on the runtime of the program.
#[derive(Debug)]
struct Sender {
    client: reqwest::Client,
    runtime: Handle,
    headers: HeaderMap,
}

impl Sender {
    fn new(target: &Target, runtime: &Handle) -> Result<Self> {
        let client = reqwest::Client::builder()
            // Another address must not get the headers.
            .redirect(reqwest::redirect::Policy::none())
            .timeout(target.timeout)
            .build()
            .map_err(|error| {
                let text = "The HTTP client for the telemetry did not start.";
                Error::new(ErrorKind::Integration, text).with_source(error)
            })?;
        Ok(Self {
            client,
            runtime: runtime.clone(),
            headers: target.headers.clone(),
        })
    }

    /// The library adds the headers of the variables of the process by itself, also when the program gave others or none. So only what
    /// describes the body stays from it.
    fn headers(&self, made: &HeaderMap) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for name in [CONTENT_TYPE, CONTENT_ENCODING, USER_AGENT] {
            if let Some(value) = made.get(&name) {
                headers.insert(name, value.clone());
            }
        }
        headers.extend(self.headers.clone());
        headers
    }
}

#[async_trait]
impl HttpClient for Sender {
    async fn send_bytes(
        &self,
        mut request: Request<Bytes>,
    ) -> std::result::Result<Response<Bytes>, HttpError> {
        *request.headers_mut() = self.headers(request.headers());
        let client = self.client.clone();
        let work = async move { HttpClient::send_bytes(&client, request).await };
        self.runtime.spawn(work).await?
    }
}
