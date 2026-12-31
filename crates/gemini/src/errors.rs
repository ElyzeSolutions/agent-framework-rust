//! What went wrong at the service, for the chat client and for the embedding client.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_transport::{Body, ServiceError, TransportError};
use http::{HeaderMap, StatusCode};
use serde_json::Value;

/// An error can hold the page of a gateway, but no images.
const LONGEST_ERROR: usize = 1024 * 1024;

/// The kinds and the words of one client.
pub(crate) struct Words {
    pub(crate) failed: (ErrorKind, &'static str),
    pub(crate) refused_login: (ErrorKind, &'static str),
    pub(crate) wrong_request: (ErrorKind, &'static str),
}

impl Words {
    /// The error for an answer of the service.
    pub(crate) fn of(&self, cause: ServiceError) -> Error {
        let status = cause.status.map(|status| status.as_u16());
        let (kind, words) = match status {
            Some(401 | 403) => self.refused_login,
            Some(400..500) => self.wrong_request,
            _ => self.failed,
        };
        Error::new(kind, format!("{words}: {cause}")).with_source(cause)
    }

    /// The error for a request without an answer.
    pub(crate) fn no_answer(&self, cause: TransportError) -> Error {
        let (kind, words) = self.failed;
        Error::new(kind, format!("{words}: {cause}")).with_source(cause)
    }

    /// The error for a status that is not a success.
    pub(crate) async fn refusal(
        &self,
        status: StatusCode,
        headers: HeaderMap,
        body: Body,
    ) -> Error {
        // The status says enough when the body breaks.
        let body = body.read(LONGEST_ERROR).await.unwrap_or_default();
        let value = serde_json::from_slice(&body).unwrap_or_default();
        let error = error_of(&value);
        let field = |name| error?.get(name)?.as_str().map(str::to_owned);
        let cause = ServiceError::new(status, headers, body)
            .with_code(field("status"))
            .with_message(field("message"));
        self.of(cause)
    }

    /// The error in an answer that began well, when this is one.
    pub(crate) fn inside(&self, value: &Value) -> Option<Error> {
        let error = error_of(value)?;
        let status = error.get("code").and_then(Value::as_u64);
        let status = status.and_then(|code| StatusCode::from_u16(u16::try_from(code).ok()?).ok());
        let field = |name| error.get(name)?.as_str().map(str::to_owned);
        let cause = ServiceError::new(status, HeaderMap::new(), value.to_string())
            .with_code(field("status"))
            .with_message(field("message"));
        Some(self.of(cause))
    }
}

/// The error object. Some answers have it inside of a list.
fn error_of(value: &Value) -> Option<&Value> {
    let value = value
        .as_array()
        .and_then(|list| list.first())
        .unwrap_or(value);
    value.get("error").filter(|error| error.is_object())
}
