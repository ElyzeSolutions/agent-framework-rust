//! What a caller reads when the server says no.

use std::borrow::Cow;

use crate::json::Json as _;
use agent_framework_core::types::Error;
use agent_framework_hosting::{HostError, web};
use axum::response::{IntoResponse, Response};
use http::StatusCode;
use serde_json::{Value, json};

/// The result of a request.
pub type Answer<T> = Result<T, Refusal>;

/// An error with its body. The screen reads two forms: `{"detail": …}` and `{"error": {"message", "type", "code"}}`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Refusal {
    /// The status of the HTTP answer.
    pub status: StatusCode,
    /// The body.
    pub body: Value,
}

impl Refusal {
    /// The form `{"detail": …}`.
    pub fn detail(status: StatusCode, detail: impl Into<Value>) -> Self {
        let detail = detail.into();
        Self {
            status,
            body: json!({ "detail": detail }),
        }
    }

    /// The form of the service of OpenAI.
    #[must_use]
    pub fn error(status: StatusCode, message: &str, kind: &str, code: Option<&str>) -> Self {
        Self {
            status,
            body: json!({ "error": { "message": message, "type": kind, "code": code } }),
        }
    }

    /// The request has a mistake, in the form of the service of OpenAI.
    #[must_use]
    pub fn invalid(status: StatusCode, message: &str) -> Self {
        Self::error(status, message, "invalid_request_error", None)
    }

    /// Nothing with this name is here.
    #[must_use]
    pub fn missing(what: &str) -> Self {
        Self::detail(StatusCode::NOT_FOUND, what)
    }

    /// The text for a person.
    #[must_use]
    pub fn message(&self) -> Cow<'_, str> {
        let texts = [
            self.body.at("detail"),
            self.body.at("detail").at("error").at("message"),
            self.body.at("error").at("message"),
        ];
        let text = texts.into_iter().find_map(Value::as_str);
        text.map_or_else(|| Cow::Owned(self.body.to_string()), Cow::Borrowed)
    }
}

impl From<HostError> for Refusal {
    fn from(error: HostError) -> Self {
        Self {
            status: error.status,
            body: error.to_json(),
        }
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        web::json(self.status, &self.body)
    }
}

/// The text of an error for the caller. Only a developer reads the reason. It is on the own computer or behind a token.
pub(crate) fn shown(error: &Error, what: &str, is_developer: bool) -> String {
    if is_developer {
        format!("{what} failed: {error}")
    } else {
        format!("{what} failed")
    }
}
