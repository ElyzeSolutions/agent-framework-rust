//! The form of an error, and who has to act.

use agent_framework_hosting::web::json;
use axum::response::Response;
use http::{HeaderName, HeaderValue, StatusCode};
use serde_json::json;

use crate::headers;

/// Who has to act after an error. The service counts the errors of a program with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorSource {
    /// The caller, or the program of the developer.
    User,
    /// The host or the service.
    Platform,
    /// A service that the program called.
    Upstream,
}

impl ErrorSource {
    const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Platform => "platform",
            Self::Upstream => "upstream",
        }
    }

    /// Writes the source into the headers of an answer.
    pub fn mark(self, response: &mut Response) {
        let name = HeaderName::from_static(headers::ERROR_SOURCE);
        let value = HeaderValue::from_static(self.as_str());
        response.headers_mut().insert(name, value);
    }
}

/// The body `{"error": {"code", "message"}}`, which all servers of the service have.
#[must_use]
pub fn error_response(
    status: StatusCode,
    code: &str,
    message: &str,
    source: ErrorSource,
) -> Response {
    let body = json!({"error": {"code": code, "message": message}});
    let mut response = json(status, &body);
    source.mark(&mut response);
    response
}
