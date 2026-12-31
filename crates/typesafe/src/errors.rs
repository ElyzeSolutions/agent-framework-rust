//! What went wrong.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_transport::{ServiceError, TransportError, TransportResponse};
use serde_json::Value;

/// An error can hold the page of a gateway, but no more.
const LONGEST_ERROR: usize = 1024 * 1024;

/// The header with the id of a request.
pub(crate) const REQUEST_ID: &str = "x-typesafe-request-id";

pub(crate) fn wrong_request(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}

pub(crate) fn wrong_answer(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::ChatClientInvalidResponse, text)
}

pub(crate) fn no_answer(cause: TransportError) -> Error {
    let text = format!("TypeSafe request failed: {cause}");
    Error::new(ErrorKind::ChatClient, text).with_source(cause)
}

/// The error for a status that is not a success.
pub(crate) async fn refusal(answer: TransportResponse) -> Error {
    // The status says enough when the body breaks.
    let body = answer.body.read(LONGEST_ERROR).await.unwrap_or_default();
    let value: Value = serde_json::from_slice(&body).unwrap_or_default();
    let status = answer.status;
    let id = answer.headers.get(REQUEST_ID);
    let id = id.and_then(|id| id.to_str().ok()).map(str::to_owned);
    let (kind, what) = match status.as_u16() {
        401 | 403 => (
            ErrorKind::ChatClientInvalidAuth,
            "TypeSafe authentication failed",
        ),
        400 | 404 | 422 => (
            ErrorKind::ChatClientInvalidRequest,
            "Invalid TypeSafe request",
        ),
        _ => (ErrorKind::ChatClient, "TypeSafe request failed"),
    };
    let cause = ServiceError::new(status, answer.headers, body).with_message(message(&value));
    let mut text = format!("{what}: {}", status.as_u16());
    if let Some(message) = &cause.message {
        text.push(' ');
        text.push_str(message);
    }
    if let Some(id) = id {
        text = format!("{text} (request_id={id})");
    }
    Error::new(kind, text).with_source(cause)
}

/// The text of an error. A list has one entry for each wrong field. The value of such a field is left out: it can be a word of a person.
fn message(body: &Value) -> Option<String> {
    let text = |value: &Value| match value {
        Value::String(text) => Some(text.clone()),
        other => Some(other.get("message")?.as_str()?.to_owned()),
    };
    let field = |name| body.get(name).and_then(text);
    if let Some(text) = field("error")
        .or_else(|| field("message"))
        .or_else(|| field("detail"))
    {
        return Some(text);
    }
    let entry = |entry: &Value| {
        let text = entry.get("msg")?.as_str()?;
        let place = entry.get("loc").and_then(Value::as_array);
        let place = place.into_iter().flatten().filter_map(|step| match step {
            Value::String(name) if name == "body" => None,
            Value::String(name) => Some(name.clone()),
            other => Some(other.to_string()),
        });
        let place = place.collect::<Vec<_>>().join(".");
        Some(if place.is_empty() {
            text.to_owned()
        } else {
            format!("{place}: {text}")
        })
    };
    let entries = body.get("detail")?.as_array()?.iter().filter_map(entry);
    let entries = entries.collect::<Vec<_>>().join("; ");
    Some(entries).filter(|text| !text.is_empty())
}
