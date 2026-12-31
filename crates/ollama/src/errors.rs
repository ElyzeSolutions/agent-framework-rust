//! What went wrong at the service, for the chat client and for the embedding client.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_transport::{
    ServiceError, TransportError, TransportErrorKind, TransportResponse,
};
use http::HeaderMap;
use serde_json::Value;

/// An error can hold the page of a gateway, but no more.
const LONGEST_ERROR: usize = 1024 * 1024;

/// The kind and the first words of each error of one client.
#[derive(Clone, Copy)]
pub(crate) struct Failure(pub(crate) ErrorKind, pub(crate) &'static str);

impl Failure {
    fn of(self, cause: ServiceError) -> Error {
        Error::new(self.0, format!("{}: {cause}", self.1)).with_source(cause)
    }

    /// The error for a request without an answer.
    pub(crate) fn no_answer(self, cause: TransportError) -> Error {
        let hint = match cause.kind() {
            TransportErrorKind::Connect => ". Is Ollama installed and running?",
            _ => "",
        };
        Error::new(self.0, format!("{}: {cause}{hint}", self.1)).with_source(cause)
    }

    /// The error for a status that is not a success.
    pub(crate) async fn refusal(self, answer: TransportResponse) -> Error {
        // The status says enough when the body breaks.
        let body = answer.body.read(LONGEST_ERROR).await.unwrap_or_default();
        let value = serde_json::from_slice(&body).unwrap_or_default();
        let cause = ServiceError::new(answer.status, answer.headers, body);
        self.of(cause.with_message(message(&value)))
    }

    /// The error in an answer that began well, when this is one.
    pub(crate) fn inside(self, value: &Value) -> Option<Error> {
        let message = message(value)?;
        let cause = ServiceError::new(None, HeaderMap::new(), value.to_string());
        Some(self.of(cause.with_message(Some(message))))
    }
}

/// The text of an error. Ollama sends a text, and some gateways an object.
fn message(value: &Value) -> Option<String> {
    let error = value.get("error")?;
    let text = error.as_str().or_else(|| error.get("message")?.as_str())?;
    Some(text.to_owned()).filter(|text| !text.is_empty())
}
