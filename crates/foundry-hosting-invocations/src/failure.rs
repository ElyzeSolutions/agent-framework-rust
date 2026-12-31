//! What the caller learns when a turn fails.

use std::borrow::Cow;

use agent_framework_core::telemetry::{Telemetry, error_name};
use agent_framework_core::types::Error;
use agent_framework_foundry_hosting::{
    ErrorSource, InvalidHostedRequest, RefusalKind, SessionConflict, is_session_conflict,
};
use agent_framework_hosting::web::json;
use agent_framework_hosting::{HostError, sse};
use axum::response::Response;
use http::StatusCode;
use serde_json::{Value, json};

/// The end of a turn without an answer. All its texts are for the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    status: StatusCode,
    code: Cow<'static, str>,
    message: Cow<'static, str>,
    source: ErrorSource,
}

impl Failure {
    fn new(
        status: StatusCode,
        code: impl Into<Cow<'static, str>>,
        message: impl Into<Cow<'static, str>>,
        source: ErrorSource,
    ) -> Self {
        Self {
            status,
            code: code.into(),
            message: message.into(),
            source,
        }
    }

    /// The host cannot start the turn, and the text says why.
    pub(crate) fn setup(message: impl Into<Cow<'static, str>>, source: ErrorSource) -> Self {
        let status = StatusCode::INTERNAL_SERVER_ERROR;
        Self::new(status, "request_preparation_failed", message, source)
    }

    /// The parser or the function that makes the agent failed.
    pub(crate) fn preparation() -> Self {
        Self::setup("Failed to prepare invocation request.", ErrorSource::User)
    }

    /// The agent asks the caller for something that this host cannot send.
    pub(crate) fn output(message: impl Into<Cow<'static, str>>) -> Self {
        let status = StatusCode::INTERNAL_SERVER_ERROR;
        Self::new(status, "invalid_agent_output", message, ErrorSource::User)
    }

    /// The agent or a store failed.
    pub(crate) fn invocation() -> Self {
        let status = StatusCode::INTERNAL_SERVER_ERROR;
        let text = "Agent invocation failed.";
        Self::new(status, "invocation_failed", text, ErrorSource::User)
    }

    pub(crate) fn locked() -> Self {
        let text = "Another request is currently operating on this session. Please retry in a few seconds.";
        let status = StatusCode::BAD_REQUEST;
        Self::new(status, "conversation_locked", text, ErrorSource::User)
    }

    /// The text that an error has for the caller. `None`: the error is not for the caller.
    pub(crate) fn of_refusal(error: &Error) -> Option<Self> {
        InvalidHostedRequest::find(error).map(Self::from)
    }

    /// The failure of a run or of a store.
    pub(crate) fn of_run(error: &Error) -> Self {
        if let Some(refusal) = Self::of_refusal(error) {
            return refusal;
        }
        if is_session_conflict(error) {
            return SessionConflict.into();
        }
        Self::invocation()
    }

    /// Writes a failure into the log that has no other error behind it. Its text is for the caller, so it has no secret.
    pub(crate) fn log(&self) {
        tracing::error!(error_type = %self.code, "{}", self.message);
    }

    fn body(&self) -> Value {
        json!({"message": self.message, "code": self.code, "status": self.status.as_u16()})
    }

    pub(crate) fn to_response(&self) -> Response {
        let mut response = json(self.status, &json!({"error": self.body()}));
        self.source.mark(&mut response);
        response
    }

    /// The last event of a stream.
    pub(crate) fn to_event(&self) -> String {
        // Text and numbers always have a JSON form.
        sse::event("error", &self.body()).unwrap_or_default()
    }
}

impl From<&InvalidHostedRequest> for Failure {
    fn from(refusal: &InvalidHostedRequest) -> Self {
        let (status, code) = match refusal.kind() {
            RefusalKind::Turn => (StatusCode::BAD_REQUEST, "invalid_agent_turn"),
            RefusalKind::Continuation => (StatusCode::CONFLICT, "invalid_agent_turn"),
            _ => (StatusCode::BAD_REQUEST, "invalid_request"),
        };
        let message = refusal.message().to_owned();
        Self::new(status, code, message, ErrorSource::User)
    }
}

impl From<SessionConflict> for Failure {
    fn from(_: SessionConflict) -> Self {
        let text = "Another request advanced this agent session; reload before retrying.";
        let status = StatusCode::CONFLICT;
        Self::new(status, "session_conflict", text, ErrorSource::User)
    }
}

/// The body did not arrive, or it is too large.
impl From<HostError> for Failure {
    fn from(error: HostError) -> Self {
        let code = error.code.unwrap_or(Cow::Borrowed("invalid_request"));
        Self::new(error.status, code, error.message, ErrorSource::User)
    }
}

/// Writes the kind of an error into the log. Its text can have a part of a conversation, so it needs the switch for private data.
pub(crate) fn log(telemetry: &Telemetry, what: &str, error: &Error) {
    let error_type = error_name(error);
    if telemetry.is_sensitive() {
        tracing::error!(error_type, %error, "{what}");
    } else {
        tracing::error!(error_type, "{what}");
    }
}
