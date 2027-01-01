//! Sends a request to the service of `OpenAI`, so a developer can compare an own agent with a plain model.

use std::collections::VecDeque;
use std::sync::Arc;

use agent_framework_core::Environment;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_transport::{
    Body, Event, EventReader, Login, Transport, TransportError, TransportRequest,
    TransportResponse, fixed_token,
};
use futures_util::{Stream, StreamExt as _, stream};
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use serde_json::{Value, json};

use crate::json::Json as _;
use crate::map::short_id;

/// The most bytes of one whole answer.
const LONGEST: usize = 64 * 1024 * 1024;
/// The most bytes of an answer with an error.
const LONGEST_ERROR: usize = 64 * 1024;

/// The way to the service.
#[derive(Clone)]
pub struct OpenAiProxy(Arc<dyn Transport>);

impl std::fmt::Debug for OpenAiProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiProxy").finish_non_exhaustive()
    }
}

/// What the service said instead of an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServiceFailure {
    /// The status. There is none when the service was not reached.
    pub status: Option<StatusCode>,
    message: String,
    kind: String,
    code: String,
}

impl OpenAiProxy {
    /// Uses this way to the service. It must add the key itself.
    pub fn new(transport: impl Transport + 'static) -> Self {
        Self(Arc::new(transport))
    }

    /// Uses the key of `OPENAI_API_KEY` and the address of `OPENAI_BASE_URL`. Without a key there is no way,
    /// and also not without the feature `http`.
    ///
    /// # Errors
    ///
    /// The address is not a URL.
    pub fn from_environment(environment: &Environment) -> Result<Option<Self>> {
        let get = |name| environment.get(name).filter(|value| !value.is_empty());
        let key = get("OPENAI_API_KEY").filter(|_| cfg!(feature = "http"));
        let Some(key) = key else {
            return Ok(None);
        };
        let address = get("OPENAI_BASE_URL");
        let address = address.unwrap_or_else(|| "https://api.openai.com/v1".into());
        let wrong = "OPENAI_BASE_URL is not the address of a service.";
        let transport = crate::way::open(&address, wrong)?;
        let login = Login::new(transport, HeaderMap::new()).with_token(fixed_token(&key));
        Ok(Some(Self::new(login)))
    }

    async fn send(&self, path: &str, body: &Value) -> std::result::Result<Body, ServiceFailure> {
        let mut request = TransportRequest::new(Method::POST, path, body.to_string());
        let json = HeaderValue::from_static("application/json");
        request.headers.insert(header::CONTENT_TYPE, json);
        let answer = self.0.send(request).await;
        let answer = answer.map_err(|error| ServiceFailure::unreached(&error))?;
        if answer.status.is_success() {
            return Ok(answer.body);
        }
        Err(ServiceFailure::read(answer).await)
    }

    async fn whole(&self, path: &str, body: &Value) -> std::result::Result<Value, ServiceFailure> {
        let answer = self.send(path, body).await?;
        let bytes = answer.read(LONGEST).await;
        let bytes = bytes.map_err(|error| ServiceFailure::unreached(&error))?;
        serde_json::from_slice(&bytes)
            .map_err(|_| ServiceFailure::unexpected("The answer of the service is not JSON"))
    }

    /// The whole response.
    pub(crate) async fn respond(
        &self,
        request: JsonMap,
    ) -> std::result::Result<Value, ServiceFailure> {
        self.whole("responses", &body_of(request, false)).await
    }

    /// Makes a conversation at the service.
    pub(crate) async fn create_conversation(
        &self,
        metadata: Option<&Value>,
    ) -> std::result::Result<Value, ServiceFailure> {
        let mut body = json!({});
        if let Some(metadata) = metadata.filter(|metadata| !metadata.is_null()) {
            body.set("metadata", metadata.clone());
        }
        self.whole("conversations", &body).await
    }

    /// The events of a response, as the service writes them. A failure is an event too.
    pub(crate) fn stream(self, request: JsonMap) -> impl Stream<Item = String> + Send {
        let start = async move {
            let body = body_of(request, true);
            match self.send("responses", &body).await {
                Ok(body) => Events {
                    body: Some(body),
                    reader: EventReader::default(),
                    waiting: VecDeque::new(),
                },
                Err(failure) => Events {
                    body: None,
                    reader: EventReader::default(),
                    waiting: [failure.event()].into(),
                },
            }
        };
        stream::once(start).flat_map(|events| {
            stream::unfold(events, |mut events| async {
                let next = events.next().await?;
                Some((next, events))
            })
        })
    }
}

struct Events {
    body: Option<Body>,
    reader: EventReader,
    waiting: VecDeque<String>,
}

impl Events {
    async fn next(&mut self) -> Option<String> {
        loop {
            if let Some(frame) = self.waiting.pop_front() {
                return Some(frame);
            }
            let error = match self.body.as_mut()?.next().await {
                Some(Ok(part)) => {
                    let mut events = Vec::new();
                    let read = self.reader.read(&part, &mut events);
                    self.waiting.extend(events.iter().filter_map(frame));
                    read.err()
                }
                Some(Err(error)) => Some(error),
                None => {
                    self.body = None;
                    // An event that is cut is not JSON, so it does not go to the screen.
                    let last = self.reader.finish();
                    self.waiting.extend(last.as_ref().and_then(frame));
                    None
                }
            };
            if let Some(error) = error {
                self.body = None;
                let failure = ServiceFailure::unreached(&error);
                self.waiting.push_back(failure.event());
            }
        }
    }
}

/// The event for the screen. The word at the end of the stream is written by the route.
fn frame(event: &Event) -> Option<String> {
    let data: Value = serde_json::from_slice(&event.data).ok()?;
    Some(format!("data: {data}\n\n"))
}

/// The request without the parts that only this server knows.
fn body_of(mut request: JsonMap, is_stream: bool) -> Value {
    request.remove("extra_body");
    request.retain(|_, value| !value.is_null());
    request.insert("stream".to_owned(), is_stream.into());
    Value::Object(request)
}

impl ServiceFailure {
    /// The error when the program has no key.
    pub(crate) fn not_configured() -> Self {
        Self {
            status: Some(StatusCode::SERVICE_UNAVAILABLE),
            message: "OpenAI not configured. Set OPENAI_API_KEY environment variable.".to_owned(),
            kind: "configuration_error".to_owned(),
            code: "openai_not_configured".to_owned(),
        }
    }

    fn unexpected(text: &str) -> Self {
        Self {
            status: None,
            message: format!("Unexpected error: {text}"),
            kind: "internal_error".to_owned(),
            code: "unexpected_error".to_owned(),
        }
    }

    fn unreached(error: &TransportError) -> Self {
        let kind = error.kind();
        tracing::error!(?kind, "the service of OpenAI was not reached");
        Self::unexpected(&error.to_string())
    }

    async fn read(answer: TransportResponse) -> Self {
        let status = answer.status;
        tracing::error!(status = status.as_u16(), "the service of OpenAI said no");
        let body = answer.body.read(LONGEST_ERROR).await.unwrap_or_default();
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        let (kind, code) = match status {
            StatusCode::UNAUTHORIZED => ("authentication_error", "invalid_api_key"),
            StatusCode::FORBIDDEN => ("permission_denied", "insufficient_permissions"),
            StatusCode::TOO_MANY_REQUESTS => ("rate_limit_error", "rate_limit_exceeded"),
            _ => ("api_error", "unknown_error"),
        };
        let said = |name: &str, otherwise: &str| {
            let text = body.at("error").at(name).as_str();
            let text = text.filter(|text| !text.is_empty());
            text.unwrap_or(otherwise).to_owned()
        };
        Self {
            status: Some(status),
            message: said("message", &format!("Error code: {}", status.as_u16())),
            kind: said("type", kind),
            code: said("code", code),
        }
    }

    /// The error as the service of `OpenAI` writes it.
    pub(crate) fn body(&self) -> Value {
        let error = json!({ "message": self.message, "type": self.kind, "code": self.code });
        json!({ "error": error })
    }

    fn event(&self) -> String {
        let mut response = self.body();
        response.set("id", short_id("resp_", 32).into());
        response.set("status", "failed".into());
        let event = json!({ "type": "response.failed", "response": response });
        format!("data: {event}\n\n")
    }
}
