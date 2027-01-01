//! The way to a server: one request, and its events.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result, ShownUri};
use agent_framework_core::{Emitter, ResponseStream};
use agent_framework_transport::{
    Body, CallInfo, EventReader, ServiceError, Transport, TransportError, TransportRequest,
};
use futures_util::StreamExt as _;
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderValue};
use serde_json::Value;

use super::RunCall;

/// The most bytes of one answer when nobody chose a number.
const LONGEST_ANSWER: usize = 256 * 1024 * 1024;

/// The events of a server as JSON. The stream has no other answer.
pub type RawEvents = ResponseStream<JsonMap, ()>;

/// Sends runs to one AG-UI server. [`AgUiChatClient`](crate::AgUiChatClient) uses it; take it alone to read the events yourself.
#[derive(Clone)]
pub struct AgUiConnection {
    endpoint: Arc<str>,
    path: Arc<str>,
    transport: Arc<dyn Transport>,
    max_answer: usize,
}

impl AgUiConnection {
    /// Sends to this address, for example `https://example.com/agents/run`.
    ///
    /// The transport knows the folder, here `https://example.com/agents`. It gets the last part as the path of each request.
    pub fn new(endpoint: &str, transport: impl Transport + 'static) -> Self {
        let endpoint = endpoint.trim_end_matches('/');
        let (_, path) = split(endpoint);
        Self {
            endpoint: endpoint.into(),
            path: path.into(),
            transport: Arc::new(transport),
            max_answer: LONGEST_ANSWER,
        }
    }

    /// The most bytes of one answer, with all its events. The default is 256 MiB. A longer answer ends with an error, so a server
    /// cannot fill the memory of your program.
    #[must_use]
    pub fn max_answer(mut self, bytes: usize) -> Self {
        self.max_answer = bytes;
        self
    }

    /// The address without a slash at its end.
    #[must_use]
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// The host, when the transport knows it.
    #[must_use]
    pub fn server_address(&self) -> Option<&str> {
        self.transport.server_address()
    }

    /// Asks for a run and gives its events. Nothing is sent before the first read, and a dropped stream ends the request.
    ///
    /// An event that is not a JSON object is left out, with a warning in the log.
    pub fn post(&self, run: &RunCall) -> RawEvents {
        self.post_with(run, CallInfo::default())
    }

    /// The same, with facts for the transport.
    pub(super) fn post_with(&self, run: &RunCall, call: CallInfo) -> RawEvents {
        let body = match serde_json::to_vec(run) {
            Ok(body) => body,
            Err(error) => return RawEvents::from_error(error.into()),
        };
        let mut request = TransportRequest::new(Method::POST, &*self.path, body);
        let headers = &mut request.headers;
        headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        request.call = call;
        request.call.streamed = true;
        let transport = Arc::clone(&self.transport);
        let max = self.max_answer;
        // Safe in a log: `resume` is a yes or no here.
        tracing::debug!(
            messages = run.messages.len(),
            has_state = run.state.is_some(),
            tools = run.tools.len(),
            has_answers = run.resume.is_some(),
            "Posting a run"
        );
        RawEvents::generate(move |out| async move {
            let answer = transport.send(request).await.map_err(no_answer)?;
            if !answer.status.is_success() {
                let status = answer.status;
                tracing::error!("HTTP request failed: {}", status.as_u16());
                // The body can be long or never end, and the status says enough.
                let cause = ServiceError::new(status, answer.headers, Vec::new());
                let text = format!("The AG-UI server refused the run: HTTP {}", status.as_u16());
                return Err(Error::new(kind_of(status.as_u16()), text).with_source(cause));
            }
            read(answer.body, max, &out).await
        })
    }
}

/// The address can have a key in its query.
impl fmt::Debug for AgUiConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgUiConnection")
            .field("endpoint", &ShownUri(&self.endpoint))
            .finish_non_exhaustive()
    }
}

async fn read(mut body: Body, max: usize, out: &Emitter<JsonMap>) -> Result<()> {
    // One event can be the whole answer.
    let mut reader = EventReader::default().with_limit(max);
    let mut events = Vec::new();
    let mut length = 0_usize;
    loop {
        let part = body.next().await.transpose().map_err(no_answer)?;
        if let Some(part) = &part {
            length = length.saturating_add(part.len());
        }
        if length > max {
            let text = format!("The answer of the AG-UI server is longer than {max} bytes.");
            return Err(Error::new(ErrorKind::ChatClientInvalidResponse, text));
        }
        match &part {
            Some(part) => reader.read(part, &mut events).map_err(no_answer)?,
            None => events.extend(reader.finish()),
        }
        for event in events.drain(..) {
            if let Ok(Value::Object(event)) = serde_json::from_slice(&event.data) {
                out.send(event).await;
            } else {
                tracing::warn!("Failed to parse SSE data: it is not a JSON object");
            }
        }
        if part.is_none() {
            return Ok(());
        }
    }
}

fn no_answer(cause: TransportError) -> Error {
    let text = format!("The AG-UI server gave no complete answer: {cause}");
    Error::new(ErrorKind::ChatClient, text).with_source(cause)
}

fn kind_of(status: u16) -> ErrorKind {
    match status {
        401 | 403 => ErrorKind::ChatClientInvalidAuth,
        // The same request can work later.
        408 | 409 | 429 => ErrorKind::ChatClient,
        400..500 => ErrorKind::ChatClientInvalidRequest,
        _ => ErrorKind::ChatClient,
    }
}

/// The folder of an address, and its last part with the query.
///
/// A transport joins a path to a folder. So the address itself cannot be the folder: the request would go to `/run/`.
pub(super) fn split(endpoint: &str) -> (&str, &str) {
    let end = endpoint.find(['?', '#']).unwrap_or(endpoint.len());
    let host = endpoint.find("://").map_or(0, |start| start + 3);
    let before = endpoint.get(..end).unwrap_or_default();
    match before.rfind('/').filter(|slash| *slash >= host) {
        Some(slash) => (
            endpoint.get(..slash).unwrap_or_default(),
            endpoint.get(slash + 1..).unwrap_or_default(),
        ),
        None => (before, endpoint.get(end..).unwrap_or_default()),
    }
}
