//! Turns what the service sends back into answers of the framework.
//!
//! The client calls these functions and knows nothing else of this module. None of them keeps something between two requests.

use agent_framework_core::ChatStream;
use agent_framework_core::types::{ChatResponse, Error, ErrorKind, Result};
use agent_framework_transport::{Body, TransportError};
use http::{HeaderMap, StatusCode};

/// What the parser must know about the request and the head of its answer.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct AnswerContext {
    /// The headers of the answer.
    pub headers: HeaderMap,
    /// The option `store` of the request.
    pub store: Option<bool>,
    /// The name of the tool that runs shell commands on this machine.
    pub local_shell: Option<String>,
    /// The id of the answer that this request continues. The request is a `GET` then.
    pub continues: Option<String>,
}

/// Reads a whole body with a status of success.
///
/// # Errors
///
/// The body is not an answer of the Responses API.
pub fn read_body(_body: &[u8], _context: &AnswerContext) -> Result<ChatResponse> {
    Err(missing())
}

/// Reads the events of a body with a status of success. The final answer is all updates together.
pub fn read_events(_body: Body, _context: AnswerContext) -> ChatStream {
    ChatStream::from_error(missing())
}

/// The error for a status that is not a success.
#[must_use]
pub fn service_error(_status: StatusCode, _headers: &HeaderMap, _body: &[u8]) -> Error {
    missing()
}

/// The error for a request without an answer.
#[must_use]
pub fn no_answer(error: TransportError) -> Error {
    missing().with_source(error)
}

fn missing() -> Error {
    Error::new(ErrorKind::ChatClient, "The parser is not written yet.")
}
