//! An answer with an error, before or instead of an answer of the agent.

use std::borrow::Cow;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, JsonMap};
use agent_framework_foundry_hosting::{
    ErrorSource, InvalidHostedRequest, StoreError, StoreErrorKind, log_failure,
};
use agent_framework_hosting::HostError;
use agent_framework_hosting::web::json;
use axum::response::Response;
use http::StatusCode;
use serde_json::{Value, json};

use crate::failure::{Failure, LOCKED, LOCKED_TEXT};

type Text = Cow<'static, str>;

/// What the caller gets as an error of HTTP. All its texts are for the caller.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Refusal {
    status: StatusCode,
    code: Text,
    message: Text,
    param: Option<Text>,
    kind: &'static str,
    source: ErrorSource,
    details: Vec<Value>,
}

impl Refusal {
    fn new(status: StatusCode, code: impl Into<Text>, message: impl Into<Text>) -> Self {
        Self {
            status,
            code: code.into(),
            message: message.into(),
            param: None,
            kind: "invalid_request_error",
            source: ErrorSource::User,
            details: Vec::new(),
        }
    }

    /// The request has a mistake.
    pub(crate) fn wrong(code: impl Into<Text>, message: impl Into<Text>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code, message)
    }

    /// The same with the usual code.
    pub(crate) fn invalid(message: impl Into<Text>, param: &'static str) -> Self {
        Self::wrong("invalid_request_error", message).of(param)
    }

    /// Names the field or the parameter with the mistake.
    pub(crate) fn of(mut self, param: impl Into<Text>) -> Self {
        self.param = Some(param.into());
        self
    }

    pub(crate) fn with_details(mut self, details: Vec<Value>) -> Self {
        self.details = details;
        self
    }

    /// There is no such answer. An answer of another user looks the same.
    pub(crate) fn not_found(id: &str) -> Self {
        let text = format!("Response with id '{id}' not found.");
        Self::new(StatusCode::NOT_FOUND, "invalid_request_error", text).of("response_id")
    }

    pub(crate) fn locked() -> Self {
        Self::wrong(LOCKED, LOCKED_TEXT).of("conversation")
    }

    pub(crate) fn id_in_use() -> Self {
        let text =
            "An active execution or retained replay stream with this response ID already exists.";
        let conflict = Self::new(StatusCode::CONFLICT, "response_id_conflict", text);
        Self {
            kind: "conflict",
            ..conflict.of("response_id")
        }
    }

    pub(crate) fn closing() -> Self {
        let text = "Server is shutting down.";
        Self {
            kind: "server_error",
            source: ErrorSource::Platform,
            ..Self::new(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable", text)
        }
    }

    /// Something broke. The reason is only in the log.
    pub(crate) fn broken(source: ErrorSource) -> Self {
        let status = StatusCode::INTERNAL_SERVER_ERROR;
        Self {
            kind: "server_error",
            source,
            ..Self::new(status, "server_error", "internal server error")
        }
    }

    /// The store failed. The log gets the kind of the error.
    pub(crate) fn of_store(telemetry: &Telemetry, what: &str, error: StoreError) -> Self {
        log_failure(telemetry, what, &Error::from(error));
        Self::broken(ErrorSource::Platform)
    }

    pub(crate) fn to_response(&self, request_id: &str) -> Response {
        let mut error = JsonMap::from_iter([
            ("code".to_owned(), json!(self.code)),
            ("message".to_owned(), json!(self.message)),
            ("param".to_owned(), json!(self.param)),
            ("type".to_owned(), json!(self.kind)),
        ]);
        if !self.details.is_empty() {
            error.insert("details".to_owned(), json!(self.details));
        }
        if !request_id.is_empty() {
            let more = json!({"request_id": request_id});
            error.insert("additionalInfo".to_owned(), more);
        }
        let mut response = json(self.status, &json!({"error": error}));
        self.source.mark(&mut response);
        response
    }
}

impl From<&InvalidHostedRequest> for Refusal {
    fn from(refusal: &InvalidHostedRequest) -> Self {
        Self::wrong("invalid_value", refusal.message().to_owned())
    }
}

impl From<Failure> for Refusal {
    fn from(failure: Failure) -> Self {
        Self::wrong("invalid_value", failure.message().to_owned())
    }
}

/// The body did not arrive, it is too large, or it is no JSON.
impl From<HostError> for Refusal {
    fn from(error: HostError) -> Self {
        let code = error.code.unwrap_or(Cow::Borrowed("invalid_request_error"));
        Self {
            param: error.param,
            ..Self::new(error.status, code, error.message)
        }
    }
}

/// True for an answer that is not there.
pub(crate) fn is_missing(error: &StoreError) -> bool {
    error.kind() == StoreErrorKind::NotFound
}
