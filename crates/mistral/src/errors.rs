//! What went wrong at the service, for the chat client and for the embedding client.

use std::fmt::Display;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_transport::{ServiceError, TransportError, TransportResponse};
use http::HeaderMap;
use serde_json::Value;

/// An error can hold the page of a gateway, but no more.
const LONGEST_ERROR: usize = 1024 * 1024;

/// The words and the kinds of the errors of one client.
#[derive(Clone, Copy)]
pub(crate) struct Failure {
    /// What the client asked for.
    pub(crate) what: &'static str,
    /// The request failed for another reason.
    pub(crate) failed: ErrorKind,
    pub(crate) wrong_login: ErrorKind,
    pub(crate) wrong_request: ErrorKind,
    pub(crate) wrong_answer: ErrorKind,
}

impl Failure {
    /// The error for a request without an answer.
    pub(crate) fn no_answer(self, cause: TransportError) -> Error {
        let text = format!("Mistral {} request failed: {cause}", self.what);
        Error::new(self.failed, text).with_source(cause)
    }

    /// The error for an answer in a form that nobody knows.
    pub(crate) fn invalid(self, why: impl Display) -> Error {
        let text = format!("Mistral {} response was invalid: {why}", self.what);
        Error::new(self.wrong_answer, text)
    }

    /// The error for a status that is not a success.
    pub(crate) async fn refusal(self, answer: TransportResponse) -> Error {
        // The status says enough when the body breaks.
        let body = answer.body.read(LONGEST_ERROR).await.unwrap_or_default();
        let value: Value = serde_json::from_slice(&body).unwrap_or_default();
        let kind = match answer.status.as_u16() {
            401 | 403 => self.wrong_login,
            400..500 => self.wrong_request,
            _ => self.failed,
        };
        let status = answer.status.as_u16();
        let cause = ServiceError::new(answer.status, answer.headers, body)
            .with_code(code(&value))
            .with_message(message(&value));
        self.with(kind, &format!(" with status {status}"), cause)
    }

    /// The error in an answer that began well, when this is one.
    pub(crate) fn inside(self, value: &Value) -> Option<Error> {
        let inner = value.get("error").filter(|error| !error.is_null());
        let is_error = value.get("object").and_then(Value::as_str) == Some("error");
        let error = inner.or_else(|| is_error.then_some(value))?;
        let cause = ServiceError::new(None, HeaderMap::new(), value.to_string())
            .with_code(code(error))
            .with_message(message(error));
        Some(self.with(self.failed, "", cause))
    }

    fn with(self, kind: ErrorKind, how: &str, cause: ServiceError) -> Error {
        let mut text = format!("Mistral {} request failed{how}", self.what);
        for part in [&cause.code, &cause.message].into_iter().flatten() {
            text.push_str(": ");
            text.push_str(part);
        }
        Error::new(kind, text).with_source(cause)
    }
}

/// The code is a text or a number. When there is none, the type of the error says as much.
fn code(error: &Value) -> Option<String> {
    let code = |name| match error.get(name)? {
        Value::String(code) => Some(code.clone()),
        Value::Number(code) => Some(code.to_string()),
        _ => None,
    };
    code("code").or_else(|| code("type"))
}

/// The text of an error. Mistral sends a text, or a list with one entry for each wrong field.
///
/// Such an entry repeats the wrong value in `input`. It can be a word of a person, so it does not go into the text.
fn message(error: &Value) -> Option<String> {
    let known = error.get("message").or_else(|| error.get("detail"));
    let known = known.or_else(|| error.is_string().then_some(error))?;
    let list = known.get("detail").unwrap_or(known);
    if let Some(text) = list.as_str() {
        return Some(text.to_owned());
    }
    let entry = |entry: &Value| {
        let text = entry.get("msg")?.as_str()?;
        let place = entry.get("loc").and_then(Value::as_array);
        let place = place.into_iter().flatten().map(|step| match step {
            Value::String(name) => name.clone(),
            other => other.to_string(),
        });
        let place: Vec<_> = place.collect();
        Some(format!("{} ({})", text, place.join(".")))
    };
    let entries: Vec<_> = list.as_array()?.iter().filter_map(entry).collect();
    Some(entries.join("; "))
}
