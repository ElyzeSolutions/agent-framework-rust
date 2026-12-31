//! The answer of a turn that failed.

use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, Error, ErrorContent, Message, Role,
};
use chrono::{DateTime, Utc};
use serde_json::json;

use crate::time;

/// The model gave an answer that is not in the form that the caller wants. The reason has parts of the answer, so it is not shown.
pub(super) const WRONG_FORM: &str = "Validation failed with 1 error(s). Input details omitted.";

/// The code of a turn that somebody stopped.
pub(crate) const STOPPED: &str = "Cancelled";

/// What the caller reads. `code` is the kind of the error.
pub(super) fn failed(
    code: &str,
    message: &str,
    correlation_id: &str,
    now: DateTime<Utc>,
) -> AgentResponse {
    let error = ErrorContent {
        message: Some(message.to_owned()),
        error_code: Some(code.to_owned()),
        ..ErrorContent::default()
    };
    let text = if message == WRONG_FORM {
        message.to_owned()
    } else {
        format!("{code}: {message}")
    };
    let contents = vec![Content::new(ContentKind::Error(error)), Content::text(text)];
    let mut response = AgentResponse::new(vec![Message::new(Role::ASSISTANT, contents)]);
    response.created_at = Some(time::write(now));
    let facts = [
        ("durable_status", "error"),
        ("correlation_id", correlation_id),
    ];
    for (name, value) in facts {
        let properties = &mut response.additional_properties;
        properties.insert(name.to_owned(), json!(value));
    }
    response
}

/// The name of the kind of an error, for example `ChatClient`.
pub(super) fn code(error: &Error) -> String {
    format!("{:?}", error.kind())
}
