//! Sends one request and turns a refusal into an error. All clients of this crate use it.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::mark_feature_used;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{ChatRequest, ClientInfo, Delivery, ModelCallInfo};
use agent_framework_transport::{
    CallOptions, ExtraHeaders, Socket, SocketAnswer, Transport, TransportRequest,
    TransportResponse, encoded,
};
use bytes::Bytes;
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderValue};

use super::Service;
use crate::response::{no_answer, service_error};

/// An answer can hold images.
const LONGEST_BODY: usize = 256 * 1024 * 1024;
const LONGEST_ERROR: usize = 1024 * 1024;

/// The way to the service.
pub(crate) struct Sender {
    pub(crate) service: Service,
    pub(crate) transport: Arc<dyn Transport>,
    /// Goes after each path, for example `api-version=preview`.
    pub(super) query: Option<String>,
    /// The path names the deployment.
    pub(super) by_deployment: bool,
    pub(super) idle_timeout: Option<Duration>,
    /// The number of this client in the list of used features.
    pub(super) feature: u8,
}

impl Sender {
    /// What a client says about itself. The fields about conversations have the values of an API that keeps nothing.
    pub(crate) fn info(&self) -> ClientInfo {
        ClientInfo {
            provider: self.service.provider.into(),
            model: self.service.model.clone(),
            server_address: self.transport.server_address().map(str::to_owned),
            ..ClientInfo::default()
        }
    }

    /// A request with a JSON body. `path` is for example `chat/completions`.
    pub(crate) fn post(
        &self,
        path: &str,
        model: Option<&str>,
        body: impl Into<Bytes>,
        extra: &JsonMap,
    ) -> Result<TransportRequest> {
        let mut out = match model.filter(|_| self.by_deployment) {
            None => self.request(Method::POST, path, Vec::new(), body, extra)?,
            Some(model) => {
                let path = format!("deployments/{}/{path}", encoded(model));
                self.request(Method::POST, &path, Vec::new(), body, extra)?
            }
        };
        let json = HeaderValue::from_static("application/json");
        out.headers.entry(CONTENT_TYPE).or_insert(json);
        out.call.model = model.map(Into::into);
        Ok(out)
    }

    /// A request with the open options that are about the call: `extra_query`, `extra_headers` and `timeout`.
    pub(crate) fn request(
        &self,
        method: Method,
        path: &str,
        mut query: Vec<(String, String)>,
        body: impl Into<Bytes>,
        extra: &JsonMap,
    ) -> Result<TransportRequest> {
        let extra = CallOptions::read(extra).map_err(wrong)?;
        query.extend(extra.query);
        let mut out = TransportRequest::new(method, self.path(path, &query), body);
        out.headers = extra.headers;
        out.call.idle_timeout = extra.timeout.or(self.idle_timeout);
        Ok(out)
    }

    fn path(&self, path: &str, query: &[(String, String)]) -> String {
        let mut all: Vec<_> = query
            .iter()
            .map(|(name, value)| format!("{}={}", encoded(name), encoded(value)))
            .collect();
        // A version of this one call wins.
        if !query.iter().any(|(name, _)| name == "api-version") {
            all.extend(self.query.clone());
        }
        if all.is_empty() {
            path.to_owned()
        } else {
            format!("{path}?{}", all.join("&"))
        }
    }

    /// Sends the request and waits for the head of the answer. Another status than success is an error.
    pub(crate) async fn send(&self, request: TransportRequest) -> Result<TransportResponse> {
        mark_feature_used(self.feature);
        let answer = self.transport.send(request).await;
        let answer = answer.map_err(|error| self.explain(no_answer(error)))?;
        if answer.status.is_success() {
            return Ok(answer);
        }
        Err(self.refusal(answer).await)
    }

    /// Opens a web socket.
    pub(crate) async fn connect(&self, request: TransportRequest) -> Result<Socket> {
        mark_feature_used(self.feature);
        let answer = self.transport.connect(request).await;
        match answer.map_err(|error| self.explain(no_answer(error)))? {
            SocketAnswer::Open(socket) => Ok(socket),
            SocketAnswer::Refused(answer) => Err(self.refusal(answer).await),
        }
    }

    async fn refusal(&self, answer: TransportResponse) -> Error {
        // The status says enough when the body breaks.
        let body = answer.body.read(LONGEST_ERROR).await.unwrap_or_default();
        self.explain(service_error(answer.status, &answer.headers, &body))
    }

    /// Reads the whole body of an answer.
    pub(crate) async fn body(&self, answer: TransportResponse) -> Result<Bytes> {
        let body = answer.body.read(LONGEST_BODY).await;
        body.map_err(|error| self.explain(no_answer(error)))
    }

    /// Helps with a mistake that many programs make at Azure.
    fn explain(&self, error: Error) -> Error {
        let endpoint = self.service.azure_endpoint.as_deref().unwrap_or_default();
        let is_doubled = endpoint.trim_end_matches('/').ends_with("/openai/v1");
        if !is_doubled || error.kind() != ErrorKind::ChatClient {
            return error;
        }
        let text = format!(
            "{} If you are using Azure OpenAI key auth, pass the resource endpoint without '/openai/v1' to 'azure_endpoint', or \
             pass the full '/openai/v1' URL via 'base_url' instead.",
            error.message()
        );
        Error::new(ErrorKind::ChatClient, text).with_source(error)
    }
}

/// Adds what the request to the model says about its call.
pub(crate) fn describe(out: &mut TransportRequest, request: &ChatRequest) {
    let streamed = request.delivery == Delivery::Streamed;
    let accept = if streamed { EVENTS } else { JSON };
    describe_call(out, &request.call, streamed, accept);
}

pub(crate) const EVENTS: &str = "text/event-stream";
pub(crate) const JSON: &str = "application/json";

/// Adds the headers, the run and the deadline of a call. `accept` is the media type of the answer.
pub(crate) fn describe_call(
    out: &mut TransportRequest,
    call: &ModelCallInfo,
    streamed: bool,
    accept: &'static str,
) {
    let accept = HeaderValue::from_static(accept);
    out.headers.entry(ACCEPT).or_insert(accept);
    if let Some(ExtraHeaders(extra)) = call.values.get() {
        out.headers.extend(extra.clone());
    }
    out.call.streamed = streamed;
    out.call.run_id = Some(Arc::clone(&call.run_id)).filter(|id| !id.is_empty());
    out.call.call_index = Some(call.index).filter(|index| *index > 0);
    out.call.deadline = call.deadline;
    out.call.context = call.values.typed().clone();
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}
