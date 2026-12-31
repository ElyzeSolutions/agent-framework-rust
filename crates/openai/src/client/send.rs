//! Sends one request and turns a refusal into an error. All clients of this crate use it.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{ChatRequest, ClientInfo, Delivery, ModelCallInfo};
use agent_framework_transport::{HeaderNames, Transport, TransportRequest, TransportResponse};
use bytes::Bytes;
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;

use super::Service;
use super::wire::encoded;
use crate::response::{no_answer, service_error};

/// An answer can hold images.
const LONGEST_BODY: usize = 256 * 1024 * 1024;
const LONGEST_ERROR: usize = 1024 * 1024;

/// Headers for one call. Put them into the values of the run: `Values::new().with(ExtraHeaders(headers))`.
#[derive(Clone, Default)]
pub struct ExtraHeaders(pub HeaderMap);

/// A value can be a credential, so only the names are shown.
impl fmt::Debug for ExtraHeaders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = HeaderNames(&self.0);
        f.debug_tuple("ExtraHeaders").field(&names).finish()
    }
}

/// The way to the service.
pub(crate) struct Sender {
    pub(crate) service: Service,
    pub(crate) transport: Arc<dyn Transport>,
    /// Goes after each path, for example `api-version=preview`.
    pub(super) query: Option<String>,
    /// The path names the deployment.
    pub(super) by_deployment: bool,
    pub(super) idle_timeout: Option<Duration>,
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
        body: Vec<u8>,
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
        body: Vec<u8>,
        extra: &JsonMap,
    ) -> Result<TransportRequest> {
        query.extend(extra_query(extra)?);
        let mut out = TransportRequest::new(method, self.path(path, &query), body);
        add_headers(&mut out.headers, extra)?;
        out.call.idle_timeout = timeout(extra)?.or(self.idle_timeout);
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
        let answer = self.transport.send(request).await;
        let answer = answer.map_err(|error| self.explain(no_answer(error)))?;
        if answer.status.is_success() {
            return Ok(answer);
        }
        // The status says enough when the body breaks.
        let body = answer.body.read(LONGEST_ERROR).await.unwrap_or_default();
        Err(self.explain(service_error(answer.status, &answer.headers, &body)))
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

/// The open option `extra_query`: more parameters of the address, for example for a gateway.
fn extra_query(options: &JsonMap) -> Result<Vec<(String, String)>> {
    let refused = || wrong("extra_query must be a mapping with texts, numbers or booleans.");
    let fields = match options.get("extra_query") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Object(fields)) => fields,
        Some(_) => return Err(refused()),
    };
    let fields = fields.iter().filter(|(_, value)| !value.is_null());
    let mut query = fields
        .map(|(name, value)| match value {
            Value::String(text) => Ok((name.clone(), text.clone())),
            Value::Number(_) | Value::Bool(_) => Ok((name.clone(), value.to_string())),
            _ => Err(refused()),
        })
        .collect::<Result<Vec<_>>>()?;
    query.sort_unstable();
    Ok(query)
}

/// The open option `extra_headers`: headers of this one call.
fn add_headers(headers: &mut HeaderMap, options: &JsonMap) -> Result<()> {
    if let Some(Value::Object(extra)) = options.get("extra_headers") {
        for (name, value) in extra {
            let value = value
                .as_str()
                .and_then(|value| HeaderValue::from_str(value).ok());
            let name = HeaderName::try_from(name).ok();
            let (Some(name), Some(value)) = (name, value) else {
                return Err(wrong(
                    "extra_headers has a name or a value that a header cannot have.",
                ));
            };
            headers.insert(name, value);
        }
    }
    Ok(())
}

/// The open option `timeout`, in seconds.
fn timeout(options: &JsonMap) -> Result<Option<Duration>> {
    match options.get("timeout") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
            .map(Some)
            .ok_or_else(|| wrong("timeout must be a number of seconds.")),
    }
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}
