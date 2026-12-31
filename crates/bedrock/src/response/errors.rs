//! What went wrong with a request or an answer, as typed values.
//!
//! A caller finds them with [`Error::downcast_ref`](agent_framework_core::types::Error::downcast_ref) or
//! [`Error::detail`](agent_framework_core::types::Error::detail).

use std::fmt;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_transport::TransportError;
use http::{HeaderMap, StatusCode};
use serde_json::Value;

/// The service refused a request or stopped an answer. It is the cause of the error of the framework.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct ServiceError {
    /// The status of the answer. `None` when the error came inside of a stream.
    pub status: Option<StatusCode>,
    /// The name of the error, for example `ThrottlingException`. Inside of a stream it starts with a small letter.
    pub code: Option<String>,
    /// The text of the service.
    pub message: Option<String>,
    /// The headers of the answer.
    pub headers: HeaderMap,
}

impl ServiceError {
    /// The id of the request in the logs of the service.
    #[must_use]
    pub fn request_id(&self) -> Option<&str> {
        request_id(&self.headers)
    }

    /// How long the service wants the caller to wait.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        let seconds = header(&self.headers, "retry-after")?.parse().ok()?;
        Duration::try_from_secs_f64(seconds).ok()
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.status {
            Some(status) => write!(f, "HTTP {}", status.as_u16())?,
            None => f.write_str("Bedrock streaming error")?,
        }
        for text in [&self.code, &self.message].into_iter().flatten() {
            write!(f, ": {text}")?;
        }
        Ok(())
    }
}

/// A header can hold a cookie, so only the other fields are shown.
impl fmt::Debug for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServiceError")
            .field("status", &self.status)
            .field("code", &self.code)
            .field("message", &self.message)
            .finish_non_exhaustive()
    }
}

impl std::error::Error for ServiceError {}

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
    let json: Value = serde_json::from_slice(body).unwrap_or_default();
    let text = |key: &str| json.get(key).and_then(Value::as_str);
    let code = header(headers, "x-amzn-errortype").or_else(|| text("__type"));
    let message = text("message").or_else(|| text("Message"));
    let cause = ServiceError {
        status: Some(status),
        code: code.map(short_name).filter(|code| !code.is_empty()),
        message: message
            .map(str::to_owned)
            .or_else(|| start_of(body))
            .filter(|text| !text.is_empty()),
        headers: headers.clone(),
    };
    let (code, message) = (
        cause.code.as_deref().unwrap_or_default(),
        cause.message.as_deref().unwrap_or_default(),
    );
    if code == "ValidationException" && message.to_ascii_lowercase().contains("outputconfig") {
        let text = format!(
            "Model '{model}' does not support structured output via outputConfig.textFormat. Check the model's Bedrock Converse \
             outputConfig/textFormat support. AWS error Code: {code}. AWS error Message: {message}"
        );
        return Error::new(ErrorKind::InvalidValue, text).with_source(cause);
    }
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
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

/// The page or the plain text of a gateway.
fn start_of(body: &[u8]) -> Option<String> {
    let is_json = serde_json::from_slice::<serde::de::IgnoredAny>(body).is_ok();
    let text = String::from_utf8_lossy(body);
    (!is_json).then(|| text.trim().chars().take(500).collect())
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
pub(crate) fn unreadable(text: impl Into<String>) -> Error {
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
