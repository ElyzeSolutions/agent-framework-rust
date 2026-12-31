//! Turns what the service sends back into answers of the framework.
//!
//! - [`read_body`]: a whole body becomes one answer.
//! - [`read_events`]: the events of a body become updates and the final answer.
//! - [`service_error`] and [`no_answer`]: there is no answer.
//!
//! What the framework has no place for is in the raw values: [`RawJson`] is the text of the service.

mod blocks;
mod citations;
mod errors;
mod events;
mod frames;
mod json;
mod results;
mod stream;
mod usage;
mod whole;

use std::fmt;

use agent_framework_core::ChatStream;
use agent_framework_core::types::{ChatResponse, Result};
use agent_framework_transport::{Body, HeaderNames};
use bytes::Bytes;

pub use errors::{Interrupted, ServiceError, no_answer, service_error};
pub use json::RawJson;

pub(crate) use blocks::CODE_TOOL;
pub(crate) use stream::read_turn;

/// What the parser must know about the request and the head of its answer.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct AnswerContext {
    /// The headers of the answer.
    pub headers: http::HeaderMap,
    /// The name of the tool that runs shell commands on this machine.
    pub local_shell: Option<String>,
    /// The program has a tool with the name `code_execution_tool`. Without one, a call with this name is code for the sandbox.
    pub has_code_tool: bool,
    /// How the events are cut.
    pub framing: Framing,
}

/// A header can hold a cookie, so only the names are shown.
impl fmt::Debug for AnswerContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnswerContext")
            .field("headers", &HeaderNames(&self.headers))
            .field("local_shell", &self.local_shell)
            .field("has_code_tool", &self.has_code_tool)
            .field("framing", &self.framing)
            .finish()
    }
}

/// How a stream is cut into events.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Framing {
    /// Server-sent events.
    #[default]
    ServerSentEvents,
    /// The binary event stream of Amazon Web Services.
    AwsEventStream,
}

/// Reads a whole body with a status of success.
///
/// # Errors
///
/// The body is not an answer of the Messages API, or the answer ended early and has a call for a tool of this program.
pub fn read_body(body: &[u8], context: &AnswerContext) -> Result<ChatResponse> {
    whole::read(&RawJson(Bytes::copy_from_slice(body)), context)
}

/// Reads the events of a body with a status of success. The final answer is all updates together.
///
/// The stream ends with an error when the service sends one, and also when the body ends before the answer does. The updates before
/// it are not a complete answer.
pub fn read_events(body: Body, context: AnswerContext) -> ChatStream {
    ChatStream::generate(|out| async move { Ok(read_turn(body, context, &out).await?.response) })
}
