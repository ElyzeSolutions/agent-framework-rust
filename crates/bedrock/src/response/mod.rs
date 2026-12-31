//! Turns what the service sends back into answers of the framework.
//!
//! - [`read_body`]: a whole body becomes one answer.
//! - [`read_events`]: the events of a body become updates, and the final answer.
//! - [`service_error`] and [`no_answer`]: there is no answer.
//!
//! The JSON of the service is in the raw value of each answer and each update: `answer.raw.get::<serde_json::Value>()`.

mod contents;
mod errors;
mod events;
mod facts;
mod stream;
mod whole;

use http::HeaderMap;

pub use agent_framework_transport::ServiceError;
pub use errors::{Interrupted, no_answer, service_error};
pub(crate) use errors::{read_error, refused};
pub use stream::read_events;
pub use whole::read_body;

/// What the parser must know about the request and the head of its answer.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct AnswerContext {
    /// The model of the request. The service does not repeat it.
    pub model: String,
    /// The id of the request in the logs of the service. It stands for the id of the answer, which this API does not have.
    pub request_id: Option<String>,
}

impl AnswerContext {
    /// The facts from the request and from the headers of the answer.
    pub fn new(model: impl Into<String>, headers: &HeaderMap) -> Self {
        Self {
            model: model.into(),
            request_id: errors::request_id(headers).map(str::to_owned),
        }
    }
}
