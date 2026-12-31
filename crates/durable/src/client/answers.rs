//! Answers that no agent wrote: the caller learns from them what became of its request.

use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, ErrorContent, Message, Role,
};
use chrono::{DateTime, Utc};
use serde_json::json;

use crate::time;

/// The scheduler has the request, and nobody waits for the answer.
pub(crate) fn accepted(correlation_id: &str, now: DateTime<Utc>) -> AgentResponse {
    let text = format!(
        "Request accepted for processing (correlation_id: {correlation_id}). Agent is executing in the background. Retrieve response via your configured streaming or callback mechanism."
    );
    let mut answer = system(Content::text(text), now);
    mark(&mut answer, "accepted", correlation_id);
    answer
}

/// The turn has an end, and this caller cannot show it. `text` has nothing of the saved state.
pub(super) fn unreadable(
    code: &str,
    text: &str,
    correlation_id: &str,
    now: DateTime<Utc>,
) -> AgentResponse {
    let mut answer = system(error(code, text), now);
    mark(&mut answer, "error", correlation_id);
    answer
}

/// Nobody knows how far the turn is. So the answer has no `durable_status`.
pub(super) fn timed_out(reads: usize, now: DateTime<Utc>) -> AgentResponse {
    let text = format!("Timeout waiting for agent response after {reads} attempts");
    system(error("response_timeout", &text), now)
}

fn error(code: &str, text: &str) -> Content {
    Content::new(ContentKind::Error(ErrorContent {
        message: Some(text.to_owned()),
        error_code: Some(code.to_owned()),
        ..ErrorContent::default()
    }))
}

fn system(content: Content, now: DateTime<Utc>) -> AgentResponse {
    let mut answer = AgentResponse::new(vec![Message::new(Role::SYSTEM, vec![content])]);
    answer.created_at = Some(time::write(now));
    answer
}

fn mark(answer: &mut AgentResponse, status: &str, correlation_id: &str) {
    for (name, value) in [
        ("durable_status", status),
        ("correlation_id", correlation_id),
    ] {
        let properties = &mut answer.additional_properties;
        properties.insert(name.to_owned(), json!(value));
    }
}
