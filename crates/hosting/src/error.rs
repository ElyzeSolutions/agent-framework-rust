//! An error for the caller of a server.

use std::borrow::Cow;
use std::fmt;

use agent_framework_core::telemetry::{Telemetry, error_name, log_text};
use agent_framework_core::types::{Error, ErrorKind};
use http::StatusCode;
use serde_json::{Value, json};

/// The result of a request.
pub type HostResult<T> = Result<T, HostError>;

/// What the caller of a server reads when a request fails. The JSON form is the one of the service of OpenAI.
///
/// Only texts for the caller belong here. [`from_run`](Self::from_run) turns the error of a run into a general text and writes the
/// reason into the log.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostError {
    /// The status of the HTTP answer.
    pub status: StatusCode,
    /// The group, for example `invalid_request_error`.
    pub kind: Cow<'static, str>,
    /// The exact mistake, for a program.
    pub code: Option<Cow<'static, str>>,
    /// The field of the request with the mistake.
    pub param: Option<Cow<'static, str>>,
    /// The text for a person.
    pub message: Cow<'static, str>,
}

const INVALID: &str = "invalid_request_error";

impl HostError {
    /// The text when the reason is not for the caller.
    pub const INTERNAL: &'static str = "An internal server error occurred.";

    /// An error with a status and a group.
    pub fn new(
        status: StatusCode,
        kind: impl Into<Cow<'static, str>>,
        message: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            status,
            kind: kind.into(),
            code: None,
            param: None,
            message: message.into(),
        }
    }

    /// The request has a mistake.
    pub fn invalid(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, INVALID, message)
    }

    /// Nothing with this id belongs to the caller. A thing of another person gives the same error.
    pub fn not_found(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::NOT_FOUND, INVALID, message)
    }

    /// The program found no owner for the request.
    #[must_use]
    pub fn unauthorized() -> Self {
        let error = Self::new(
            StatusCode::UNAUTHORIZED,
            INVALID,
            "The request needs a sign-in.",
        );
        error.with_code("unauthorized")
    }

    /// The body is larger than the server reads.
    #[must_use]
    pub fn too_large(limit: usize) -> Self {
        let text = format!("The body of the request is larger than {limit} bytes.");
        Self::new(StatusCode::PAYLOAD_TOO_LARGE, INVALID, text).with_code("request_too_large")
    }

    /// The session is larger than the server allows. The code is the one that clients of OpenAI know for it.
    #[must_use]
    pub fn too_long() -> Self {
        let text = "This conversation is too long for the server. Start a new one.";
        Self::invalid(text).with_code("context_length_exceeded")
    }

    /// The server has too much work now.
    pub fn busy(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::TOO_MANY_REQUESTS, "rate_limit_error", message)
            .with_code("rate_limit_exceeded")
    }

    /// Something went wrong here. The caller learns nothing about it.
    #[must_use]
    pub fn internal() -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            Self::INTERNAL,
        )
        .with_code("server_error")
    }

    /// Adds the code of the mistake.
    #[must_use]
    pub fn with_code(mut self, code: impl Into<Cow<'static, str>>) -> Self {
        self.code = Some(code.into());
        self
    }

    /// Adds the field with the mistake.
    #[must_use]
    pub fn with_param(mut self, param: impl Into<Cow<'static, str>>) -> Self {
        self.param = Some(param.into());
        self
    }

    /// The error of a run or of a store. The reason can have an address or a part of a request, so the caller does not get it, and the
    /// log has it only when the program allows private data.
    ///
    /// A `HostError` in the chain of causes is meant for the caller, so the caller gets it.
    #[must_use]
    pub fn from_run(error: &Error) -> Self {
        if let Some(own) = error.downcast_ref::<Self>() {
            tracing::debug!(kind = %error_name(error), "a run was refused");
            return own.clone();
        }
        if error.kind() == ErrorKind::Cancelled {
            tracing::debug!("a run was stopped");
        } else if Telemetry::process().is_sensitive() {
            tracing::error!(kind = %error_name(error), error = %log_text(error), "a run failed");
        } else {
            tracing::error!(kind = %error_name(error), "a run failed");
        }
        Self::internal()
    }

    /// The body of the answer: `{"error": {"message", "type", "param", "code"}}`.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "error": {
                "message": self.message,
                "type": self.kind,
                "param": self.param,
                "code": self.code,
            }
        })
    }
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for HostError {}
