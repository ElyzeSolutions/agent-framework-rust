//! What went wrong with a request or an answer, as typed values.
//!
//! A caller finds them with [`Error::downcast_ref`](agent_framework_core::types::Error::downcast_ref) or
//! [`Error::detail`](agent_framework_core::types::Error::detail).

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_transport::{ServiceError, TransportError};
use http::{HeaderMap, StatusCode};
use serde_json::Value;

/// The answer began and did not come to its end. It is a detail of the error.
///
/// The parts that came are not a complete answer. A call of a tool in them can be cut.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Interrupted {
    /// The id of the request in the logs of the service.
    pub request_id: Option<String>,
    /// How many events came before.
    pub events: usize,
}

/// The error for a status that is not a success. The cause is a [`ServiceError`].
#[must_use]
pub fn service_error(status: StatusCode, headers: &HeaderMap, body: &[u8], model: &str) -> Error {
    refused(read_error(status, headers, body), model)
}

/// Finds the code and the text of the service.
pub(crate) fn read_error(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> ServiceError {
    let json: Value = serde_json::from_slice(body).unwrap_or_default();
    let text = |key: &str| json.get(key).and_then(Value::as_str);
    let code = header(headers, "x-amzn-errortype").or_else(|| text("__type"));
    let message = text("message").or_else(|| text("Message"));
    ServiceError::new(status, headers.clone(), body.to_vec())
        .with_code(code.map(short_name))
        .with_message(message.map(str::to_owned))
}

/// The error of a chat that the service refused.
pub(crate) fn refused(cause: ServiceError, model: &str) -> Error {
    let code = cause.code.as_deref().unwrap_or_default();
    let message = cause.message.as_deref().unwrap_or_default();
    if code == "ValidationException" && message.to_ascii_lowercase().contains("outputconfig") {
        let text = format!(
            "Model '{model}' does not support structured output via outputConfig.textFormat. Check the model's Bedrock Converse \
             outputConfig/textFormat support. AWS error Code: {code}. AWS error Message: {message}"
        );
        return Error::new(ErrorKind::InvalidValue, text).with_source(cause);
    }
    match cause.status {
        Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => {
            failed_with(ErrorKind::ChatClientInvalidAuth, cause)
        }
        _ => failed(cause),
    }
}

/// `ValidationException` of `com.amazon.coral.validate#ValidationException:http://internal.amazon.com/`.
fn short_name(code: &str) -> String {
    let code = code.split(':').next().unwrap_or_default();
    let code = code.rsplit('#').next().unwrap_or_default();
    code.trim().to_owned()
}

/// The error for a request without an answer.
#[must_use]
pub fn no_answer(error: TransportError) -> Error {
    failed(error)
}

/// The error of a call, with its cause.
pub(super) fn failed(cause: impl std::error::Error + Send + Sync + 'static) -> Error {
    failed_with(ErrorKind::ChatClient, cause)
}

fn failed_with(kind: ErrorKind, cause: impl std::error::Error + Send + Sync + 'static) -> Error {
    let message = format!("The service failed to complete the prompt: {cause}");
    Error::new(kind, message).with_source(cause)
}

/// The service sent something that is not an answer.
pub(super) fn unreadable(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::ChatClientInvalidResponse, text)
}

/// The body ended before the answer did.
pub(super) fn interrupted(detail: Interrupted, cause: Option<TransportError>) -> Error {
    let start = "The service failed to complete the prompt: the answer was cut before its end";
    let error = |text: String| Error::new(ErrorKind::ChatClient, text);
    match cause {
        Some(cause) => error(format!("{start}: {cause}")).with_source(cause),
        None => error(start.to_owned()),
    }
    .with_detail(detail)
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let value = headers.get(name)?.to_str().ok()?.trim();
    Some(value).filter(|value| !value.is_empty())
}

pub(super) fn request_id(headers: &HeaderMap) -> Option<&str> {
    header(headers, "x-amzn-requestid")
}
