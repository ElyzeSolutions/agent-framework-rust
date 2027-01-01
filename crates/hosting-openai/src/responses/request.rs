//! A request as a run.

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{JsonMap, Message};
use agent_framework_core::{ChatOptions, RunRequest};
use agent_framework_hosting::{HostResult, new_id};
use serde_json::Value;

use super::{messages_from_responses_input, session};
use crate::AllowedOptions;

/// What a request asks the agent to do.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ResponsesRun {
    /// The input.
    pub messages: Vec<Message>,
    /// The options that the program lets through.
    pub options: ChatOptions,
    /// Whether the caller wants events.
    pub stream: bool,
}

impl From<ResponsesRun> for RunRequest {
    fn from(run: ResponsesRun) -> Self {
        Self {
            options: run.options,
            ..Self::new(run.messages)
        }
    }
}

/// Turns the body of a request into a run.
///
/// The options come from the caller, so only the ones that `allowed` lets through reach the run. What the request goes on with is
/// not a part of the run: see [`responses_session_id`](super::responses_session_id). Messages with the role `system` or `developer` are
/// left out without [`AllowedOptions::trust_client_instructions`].
///
/// # Errors
///
/// The input, an option or the id of an older answer has a wrong form.
pub fn responses_to_run(body: &JsonMap, allowed: &AllowedOptions) -> HostResult<ResponsesRun> {
    read(body, &allowed.messages_in(body, "input"), allowed)
}

/// The same, for an input that somebody cleaned already.
pub(super) fn read(
    body: &JsonMap,
    input: &Value,
    allowed: &AllowedOptions,
) -> HostResult<ResponsesRun> {
    mark_feature_used(features::HOSTING_RESPONSES);
    session::read(body)?;
    Ok(ResponsesRun {
        messages: messages_from_responses_input(input)?,
        options: allowed.read(body, option_name)?,
        stream: body.get("stream").and_then(Value::as_bool) == Some(true),
    })
}

/// The name of a field in the framework. `None`: the server reads the field itself.
fn option_name(field: &str) -> Option<&str> {
    match field {
        "agent"
        | "input"
        | "stream"
        | "previous_response_id"
        | "conversation"
        | "conversation_id" => None,
        "max_output_tokens" => Some("max_tokens"),
        "parallel_tool_calls" => Some("allow_multiple_tool_calls"),
        other => Some(other),
    }
}

/// A new id of an answer: `resp_` and 32 signs that nobody can guess.
#[must_use]
pub fn create_response_id() -> String {
    new_id("resp")
}

/// A new id of a conversation: `conv_` and 32 signs that nobody can guess.
#[must_use]
pub fn create_conversation_id() -> String {
    new_id("conv")
}
