//! How a turn ended.

use agent_framework_core::types::{AgentResponse, ContentKind, Role};
use http::StatusCode;
use serde_json::Value;

/// The code of a caller that did not wait long enough.
const TIMEOUT: &str = "response_timeout";

/// How a turn ended, for its caller.
pub(crate) struct End {
    pub(crate) status: &'static str,
    pub(crate) http: StatusCode,
    pub(crate) response: Option<String>,
    pub(crate) error: Option<String>,
    pub(crate) code: Option<String>,
    pub(crate) outcome: Option<String>,
}

impl End {
    pub(crate) fn of(answer: &AgentResponse) -> Self {
        let note = |name: &str| {
            let value = answer.additional_properties.get(name);
            value.and_then(Value::as_str)
        };
        let new = |status, http| Self {
            status,
            http,
            response: None,
            error: None,
            code: None,
            outcome: None,
        };
        let failure = Failure::of(answer);
        match note("durable_status") {
            Some("error") => Self {
                error: Some(failure.text(answer)),
                code: failure.code,
                ..new("error", StatusCode::INTERNAL_SERVER_ERROR)
            },
            Some("already_completed") => Self {
                error: Some(failure.text(answer)),
                code: failure.code,
                outcome: note("durable_outcome").map(str::to_owned),
                ..new("completed_unavailable", StatusCode::GONE)
            },
            // The turn goes on. An error would make callers send it again, and the agent would do its work twice.
            None if failure.code.as_deref() == Some(TIMEOUT) => Self {
                response: Some("Agent is still processing or timed out...".to_owned()),
                ..new("timeout", StatusCode::ACCEPTED)
            },
            _ => Self {
                response: Some(answer.text()),
                ..new("success", StatusCode::OK)
            },
        }
    }

    pub(crate) fn is_success(&self) -> bool {
        self.status == "success"
    }

    pub(crate) fn is_timeout(&self) -> bool {
        self.status == "timeout"
    }
}

/// The first error of an answer.
#[derive(Default)]
struct Failure {
    message: Option<String>,
    code: Option<String>,
}

impl Failure {
    /// An error of a tool is no error of the turn.
    fn of(answer: &AgentResponse) -> Self {
        let messages = answer.messages.iter();
        let mut parts = messages
            .filter(|message| message.role != Role::TOOL)
            .flat_map(|message| &message.contents);
        let found = parts.find_map(|part| match &part.kind {
            ContentKind::Error(error) => Some(Self {
                message: error.message.clone(),
                code: error.error_code.clone(),
            }),
            _ => None,
        });
        found.unwrap_or_default()
    }

    fn text(&self, answer: &AgentResponse) -> String {
        let texts = [self.message.clone(), Some(answer.text())];
        let found = texts.into_iter().flatten().find(|text| !text.is_empty());
        found.unwrap_or_else(|| "Agent execution failed.".to_owned())
    }
}
