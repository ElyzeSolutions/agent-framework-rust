//! What went wrong with a request or an answer, as typed values.
//!
//! A caller finds them with [`Error::downcast_ref`](agent_framework_core::types::Error::downcast_ref) or
//! [`Error::detail`](agent_framework_core::types::Error::detail).

use std::fmt;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_transport::{TransportError, TransportErrorKind};
use http::{HeaderMap, StatusCode};
use serde_json::Value;

use super::json::Fields;

/// The service refused a request or stopped an answer. It is the cause of the error of the framework.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct ServiceError {
    /// The status of the answer. `None` when the error came inside of an answer.
    pub status: Option<StatusCode>,
    /// The type of the error, for example `overloaded_error`.
    pub code: Option<String>,
    /// The text of the service.
    pub message: Option<String>,
    /// The headers of the answer.
    pub headers: HeaderMap,
    /// The error as the service sent it.
    pub body: Value,
}

impl ServiceError {
    /// The id of the request in the logs of the service.
    #[must_use]
    pub fn request_id(&self) -> Option<&str> {
        let names = [
            "request-id",
            "x-amzn-requestid",
            "x-request-id",
            "apim-request-id",
        ];
        let header = names
            .into_iter()
            .find_map(|name| header(&self.headers, name));
        header.or_else(|| self.body.filled("request_id"))
    }

    /// How long the service wants the caller to wait.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        let number = |name| header(&self.headers, name)?.parse::<f64>().ok();
        let seconds = number("retry-after-ms").map(|ms| ms / 1000.0);
        Duration::try_from_secs_f64(seconds.or_else(|| number("retry-after"))?).ok()
    }

    /// Reads a body or an event. The details are in the field `error`; Amazon has only `message`, and Google puts all in a list.
    pub(super) fn read(body: &Value) -> Self {
        let outer = body.as_array().and_then(|all| all.first()).unwrap_or(body);
        let inner = outer.field("error").unwrap_or(outer);
        let code = inner.filled("type").or_else(|| inner.filled("status"));
        let code = code
            .or_else(|| inner.filled("code"))
            .or_else(|| outer.filled("code"));
        let texts = [
            inner.filled("message"),
            outer.filled("message"),
            outer.filled("Message"),
        ];
        let text = texts.into_iter().flatten().next();
        let text = text.or_else(|| inner.as_str().filter(|text| !text.is_empty()));
        Self {
            code: code.map(str::to_owned),
            message: text.map(shortened),
            body: body.clone(),
            ..Self::default()
        }
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.status {
            Some(status) => write!(f, "HTTP {}", status.as_u16())?,
            None => f.write_str("Anthropic streaming error")?,
        }
        for part in [&self.code, &self.message].into_iter().flatten() {
            write!(f, ": {part}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A header can hold a cookie, and the body can repeat a part of the request.
        f.debug_struct("ServiceError")
            .field("status", &self.status)
            .field("code", &self.code)
            .field("message", &self.message)
            .finish_non_exhaustive()
    }
}

impl std::error::Error for ServiceError {}

/// The answer began and did not come to its end. It is a detail of the error.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Interrupted {
    /// The id of the answer, when it was known.
    pub response_id: Option<String>,
    /// How many events came before.
    pub events: usize,
}

/// The error for a status that is not a success. The cause is a [`ServiceError`].
#[must_use]
pub fn service_error(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> Error {
    let body = serde_json::from_slice(body).unwrap_or_else(|_| {
        let text = String::from_utf8_lossy(body);
        match text.trim() {
            "" => Value::Null,
            text => text.into(),
        }
    });
    failed(ServiceError {
        status: Some(status),
        headers: headers.clone(),
        ..ServiceError::read(&body)
    })
}

/// The error for a request without an answer.
#[must_use]
pub fn no_answer(error: TransportError) -> Error {
    let kind = match error.kind() {
        TransportErrorKind::Credential => ErrorKind::ChatClientInvalidAuth,
        _ => ErrorKind::ChatClient,
    };
    wrap(kind, error)
}

/// The error for what the service says. The status decides its kind. An error inside a stream has only a type.
pub(super) fn failed(cause: ServiceError) -> Error {
    let status = cause.status.filter(|status| !status.is_success());
    let status = status.map(|status| status.as_u16());
    let kind = match (status, cause.code.as_deref()) {
        (Some(401 | 403), _) | (None, Some("authentication_error" | "permission_error")) => {
            ErrorKind::ChatClientInvalidAuth
        }
        (Some(400..=499), _)
        | (None, Some("invalid_request_error" | "not_found_error" | "validationException")) => {
            ErrorKind::ChatClientInvalidRequest
        }
        _ => ErrorKind::ChatClient,
    };
    wrap(kind, cause)
}

fn wrap(kind: ErrorKind, cause: impl std::error::Error + Send + Sync + 'static) -> Error {
    let message = match kind {
        ErrorKind::ChatClientInvalidAuth => format!("Anthropic authentication failed: {cause}"),
        ErrorKind::ChatClientInvalidRequest => format!("Invalid Anthropic request: {cause}"),
        _ => format!("Anthropic chat request failed: {cause}"),
    };
    Error::new(kind, message).with_source(cause)
}

/// The service sent something that is not an answer.
pub(super) fn unreadable(cause: impl std::error::Error + Send + Sync + 'static) -> Error {
    let message = format!("Anthropic chat request failed: the answer has an unknown form: {cause}");
    Error::new(ErrorKind::ChatClientInvalidResponse, message).with_source(cause)
}

/// The body ended before the answer did.
pub(super) fn interrupted(detail: Interrupted) -> Error {
    let message = "Anthropic chat request failed: the answer was cut before its end";
    Error::new(ErrorKind::ChatClient, message).with_detail(detail)
}

/// The answer has a call for a tool of this program, and it ended early. The arguments can be cut, so the call must not run.
pub(super) fn invalidated() -> Error {
    invalid("Anthropic invalidated partial response output; local function calls must not execute.")
}

/// The same for a stream that has no end.
pub(super) fn invalidated_without_end() -> Error {
    invalid(
        "Anthropic invalidated partial response output after the response ended without message_stop; local function calls must \
         not execute.",
    )
}

/// The same for a stream that failed.
pub(crate) fn invalidated_by(cause: Error) -> Error {
    invalid(
        "Anthropic invalidated partial response output after the response stream failed; local function calls must not execute.",
    )
    .with_source(cause)
}

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::ResponseInvalidated, text)
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let value = headers.get(name)?.to_str().ok()?.trim();
    Some(value).filter(|value| !value.is_empty())
}

/// The start of a text. A page of a gateway is too long for a message; `ServiceError::body` has all of it.
fn shortened(text: &str) -> String {
    match text.char_indices().nth(500) {
        Some((end, _)) => format!("{}...", text.get(..end).unwrap_or_default()),
        None => text.to_owned(),
    }
}
