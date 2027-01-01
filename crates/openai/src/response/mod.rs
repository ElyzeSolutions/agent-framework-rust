//! Turns what the service sends back into answers of the framework.
//!
//! The client calls these functions and knows nothing else of this module. None of them keeps something between two requests.
//!
//! - [`read_body`]: a whole body becomes one answer.
//! - [`read_events`]: the events of a body become updates, one for each event, and the final answer.
//! - [`service_error`] and [`no_answer`]: there is no answer.
//!
//! What the framework has no place for is in the raw values: [`RawJson`] is the text of the service, and [`AnswerFacts`] says how the
//! answer ended.

pub(crate) mod calls;
mod citations;
mod collector;
mod computer;
pub(crate) mod errors;
mod hook;
pub(crate) mod items;
pub(crate) mod json;
pub(crate) mod lifecycle;
mod media_types;
mod parser;
mod reading;
pub(crate) mod repair;
mod results;
mod shell;
pub(crate) mod stream;
pub(crate) mod text;
mod texts;
mod thoughts;
mod whole;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::ChatStream;
use agent_framework_core::types::{ChatResponse, Content, Message, Result};
use agent_framework_transport::{Body, HeaderNames, header_text};
use bytes::Bytes;
use http::HeaderMap;

pub use errors::{
    ContentFilterCode, ContentFilterError, ContentFilterResult, ContentFilterSeverity, Interrupted,
    ServiceError, no_answer, service_error,
};
pub use hook::AnswerHook;
pub use json::RawJson;
pub use lifecycle::AnswerFacts;

/// What the parser must know about the request and the head of its answer.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct AnswerContext {
    /// The headers of the answer.
    pub headers: HeaderMap,
    /// The model of the client. Each update has it until the service names the model that it used.
    pub model: Option<String>,
    /// The option `store` of the request.
    pub store: Option<bool>,
    /// The name of the tool that runs shell commands on this machine.
    pub local_shell: Option<String>,
    /// The id of the answer that this request continues. The request is a `GET` then.
    pub continues: Option<String>,
    /// What another provider changes.
    pub hook: Option<Arc<dyn AnswerHook>>,
}

/// A header can hold a cookie, so only the names are shown.
impl fmt::Debug for AnswerContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnswerContext")
            .field("headers", &HeaderNames(&self.headers))
            .field("model", &self.model)
            .field("store", &self.store)
            .field("local_shell", &self.local_shell)
            .field("continues", &self.continues)
            .field("hook", &self.hook)
            .finish()
    }
}

impl AnswerContext {
    /// The model that really answered. Azure gives the name of the deployment in the body, and the model only here.
    fn served_model(&self) -> Option<String> {
        header_text(&self.headers, "x-ms-served-model").map(str::to_owned)
    }
}

/// Reads a whole body with a status of success.
///
/// An answer with the state `failed`, `incomplete` or `cancelled` is a result and no error. [`AnswerFacts`] says why it ended. When it
/// has a call for this program, it is an error, because the call must not run. A call in an answer that is not ready is only there for
/// information.
///
/// # Errors
///
/// The body is not an answer of the Responses API, or an item of the computer tool breaks its rules. Or the answer has a call for this
/// program and did not end as `completed`. The kind is [`ResponseInvalidated`](agent_framework_core::types::ErrorKind::ResponseInvalidated)
/// then.
pub fn read_body(body: &[u8], context: &AnswerContext) -> Result<ChatResponse> {
    whole::read(&RawJson(Bytes::copy_from_slice(body)), context)
}

/// Reads the events of a body with a status of success. The final answer is all updates together.
///
/// Each event gives one update at once. The stream ends with an error when the service sends one, and also when the body ends before
/// the answer does. Such an error has [`Interrupted`] as a detail. The updates before it are not a complete answer. A call for this program
/// needs the state `completed`, as in [`read_body`].
pub fn read_events(body: Body, context: AnswerContext) -> ChatStream {
    stream::read(body, reading::Reading::new(context))
}

/// All contents of these messages.
fn contents_of(messages: &mut [Message]) -> impl Iterator<Item = &mut Content> {
    let messages = messages.iter_mut();
    messages.flat_map(|message| &mut message.contents)
}
