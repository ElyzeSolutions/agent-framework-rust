//! The protocol of Copilot Studio: a request starts a conversation or asks a question, and the answer is a stream of activities.

use std::error::Error as StdError;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{
    Body, CallInfo, Transport, TransportError, TransportErrorKind, TransportRequest,
};
use bytes::Bytes;
use futures_util::StreamExt as _;
use http::header::{ACCEPT, CONTENT_TYPE};
use http::{HeaderValue, Method, StatusCode};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};

use crate::Activity;
use crate::events::EventReader;

const VERSION: &str = "api-version=2022-03-01-preview";

/// What stays readable in a part of a path.
const PLAIN: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// How much and how long the client reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamLimits {
    /// The most bytes of one line. The service sends each activity as one line, with all data of its connectors.
    pub line: usize,
    /// The most bytes of one answer, with everything around its activities.
    pub answer: usize,
    /// The most activities of one answer. The answer keeps each of them, also a small one.
    pub activities: usize,
    /// The longest silence between two parts of an answer. Without it the limit of the transport counts.
    pub silence: Option<Duration>,
}

impl StreamLimits {
    /// The most bytes of one line when nobody chose a number: 2 MiB, as in the Python version.
    pub const DEFAULT_LINE: usize = 2 * 1024 * 1024;
    /// The most bytes of one answer when nobody chose a number: 32 MiB.
    pub const DEFAULT_ANSWER: usize = 32 * 1024 * 1024;
    /// The most activities of one answer when nobody chose a number. In a stream, some letters can be one activity.
    pub const DEFAULT_ACTIVITIES: usize = 50_000;
}

impl Default for StreamLimits {
    fn default() -> Self {
        Self {
            line: Self::DEFAULT_LINE,
            answer: Self::DEFAULT_ANSWER,
            activities: Self::DEFAULT_ACTIVITIES,
            silence: None,
        }
    }
}

/// Talks to one agent of Copilot Studio.
///
/// The transport knows the address of the agent and the token. The client writes the paths `conversations` and `conversations/<id>`
/// below this address.
#[derive(Clone)]
pub struct CopilotClient {
    transport: Arc<dyn Transport>,
    limits: StreamLimits,
}

impl CopilotClient {
    /// A client over a transport of your program. [`ConnectionSettings::address`](crate::ConnectionSettings::address) gives the address
    /// that the transport needs.
    pub fn new(transport: impl Transport + 'static) -> Self {
        Self {
            transport: Arc::new(transport),
            limits: StreamLimits::default(),
        }
    }

    /// Uses other limits.
    #[must_use]
    pub fn with_limits(mut self, limits: StreamLimits) -> Self {
        self.limits = limits;
        self
    }

    /// The limits.
    #[must_use]
    pub fn limits(&self) -> StreamLimits {
        self.limits
    }

    /// Starts a conversation. Its id is in the activities. With `emit_start_event` the agent can greet the person.
    ///
    /// # Errors
    ///
    /// The service cannot be reached, or it refused the request.
    pub async fn start_conversation(&self, emit_start_event: bool) -> Result<Activities> {
        let body = json!({ "emitStartConversationEvent": emit_start_event });
        self.post("conversations".to_owned(), &body).await
    }

    /// Asks a question in a conversation.
    ///
    /// # Errors
    ///
    /// The id of the conversation cannot stand in an address, the service cannot be reached, or it refused the request.
    pub async fn ask_question(&self, question: &str, conversation_id: &str) -> Result<Activities> {
        let path = format!("conversations/{}", path_part(conversation_id)?);
        let body = json!({
            "activity": {
                "type": "message",
                "text": question,
                "conversation": { "id": conversation_id },
            }
        });
        self.post(path, &body).await
    }

    async fn post(&self, path: String, body: &Value) -> Result<Activities> {
        let path = format!("{path}?{VERSION}");
        let mut request = TransportRequest::new(Method::POST, path, Bytes::from(body.to_string()));
        let headers = &mut request.headers;
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
        let mut call = CallInfo::default();
        call.streamed = true;
        call.idle_timeout = self.limits.silence;
        request.call = call;
        let answer = self.transport.send(request).await.map_err(unreachable)?;
        if answer.status != StatusCode::OK {
            return Err(refused(answer.status));
        }
        Ok(Activities {
            body: Some(answer.body),
            events: EventReader::new(self.limits),
            failed: None,
        })
    }
}

impl fmt::Debug for CopilotClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CopilotClient")
            .field("server", &self.transport.server_address())
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

/// The activities of one answer. A drop stops the request.
pub struct Activities {
    /// `None` after its end.
    body: Option<Body>,
    events: EventReader,
    /// An error that waits until the caller has the activities before it.
    failed: Option<Error>,
}

impl Activities {
    /// The next activity, or `None` at the end.
    ///
    /// # Errors
    ///
    /// The connection broke, or the service sent something that is no activity.
    pub async fn next(&mut self) -> Result<Option<Activity>> {
        loop {
            if let Some(activity) = self.events.next() {
                return Ok(Some(activity));
            }
            if let Some(error) = self.failed.take() {
                self.body = None;
                return Err(error);
            }
            let Some(body) = &mut self.body else {
                return Ok(None);
            };
            let read = match body.next().await {
                Some(Ok(part)) => self.events.read(&part),
                Some(Err(error)) => Err(unreachable(error)),
                None => {
                    self.body = None;
                    self.events.finish()
                }
            };
            self.failed = read.err();
        }
    }
}

impl fmt::Debug for Activities {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Activities")
            .field("is_open", &self.body.is_some())
            .finish_non_exhaustive()
    }
}

/// One part of a path. An id comes from saved sessions, so it must not lead to another address.
pub(crate) fn path_part(id: &str) -> Result<String> {
    if matches!(id, "" | "." | "..") {
        let text = "The id of a conversation or an agent is empty or is a step in a path.";
        return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
    }
    Ok(utf8_percent_encode(id, PLAIN).to_string())
}

fn refused(status: StatusCode) -> Error {
    let kind = match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ErrorKind::AgentInvalidAuth,
        status if status.is_client_error() => ErrorKind::AgentInvalidRequest,
        _ => ErrorKind::Agent,
    };
    let text = format!(
        "Copilot Studio refused the request: HTTP {}.",
        status.as_u16()
    );
    Error::new(kind, text).with_detail(status)
}

fn unreachable(error: TransportError) -> Error {
    // The sign-in says itself what is wrong.
    if error.kind() == TransportErrorKind::Credential
        && let Some(own) = error
            .source()
            .and_then(<dyn StdError>::downcast_ref::<Error>)
    {
        return own.clone();
    }
    let kind = match error.kind() {
        TransportErrorKind::Credential => ErrorKind::AgentInvalidAuth,
        TransportErrorKind::TimedOut => ErrorKind::TimedOut,
        _ => ErrorKind::Agent,
    };
    let text = format!("Copilot Studio did not answer: {error}.");
    Error::new(kind, text).with_source(error)
}
