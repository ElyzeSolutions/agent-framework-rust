//! What went wrong with a request or an answer, as typed values.
//!
//! A caller finds them with [`Error::downcast_ref`](agent_framework_core::types::Error::downcast_ref) or
//! [`Error::detail`](agent_framework_core::types::Error::detail).

use agent_framework_core::types::{Error, ErrorKind};
pub use agent_framework_transport::ServiceError;
use agent_framework_transport::{TransportError, TransportErrorKind, header_text};
use http::{HeaderMap, StatusCode};
use serde_json::Value;

use super::json::Fields;

/// Reads a body or an event. The details are in the field `error`; Amazon has only `message`, and Google puts all in a list.
pub(super) fn read_error(body: &Value, headers: &HeaderMap) -> ServiceError {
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
    // The id of Anthropic says more than the one of a gateway before it.
    let id = header_text(headers, "request-id").or_else(|| body.filled("request_id"));
    // A text is the page or the plain text of a gateway.
    let page = inner.as_str().unwrap_or_default().to_owned();
    let mut cause = ServiceError::new(None, headers.clone(), page)
        .with_code(code.map(str::to_owned))
        .with_message(text.map(str::to_owned))
        .with_request_id(id.map(str::to_owned))
        .with_start("Anthropic streaming error");
    if !body.is_string() && !body.is_null() {
        cause.body = body.to_string().into();
    }
    cause
}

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
    let mut cause = read_error(&body, headers);
    cause.status = Some(status);
    failed(cause)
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
